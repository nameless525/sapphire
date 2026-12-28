"""Q9 late joins and AK19 coupled windows. Synthetic, prequalified alternatives.

A decision spans a common ordered partition of resource lifetimes. A physical
range ID identifies immutable backing and an exclusive bit names one resolved
controller or effector slot. All other eligibility is fixed for this walk.
"""
from dataclasses import dataclass
from itertools import product
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_animation_admission as budget
    from . import test_m7_loads as loads
    from .test_m7_scene_epoch import MAX_EPOCH, Sequence
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_animation_admission as budget
    import test_m7_loads as loads
    from test_m7_scene_epoch import MAX_EPOCH, Sequence


class Claim(NamedTuple):
    need: budget.Need = budget.EMPTY
    exclusive: int = 0


class Request(NamedTuple):
    # Class, deadline or None, actor, generation, producer and source ordinal.
    order: tuple
    options: tuple  # tuple of per-window claims per alternative, None for decline
    optional: bool = False


class State(NamedTuple):
    costs: tuple
    bank: int
    scene: int
    exclusive: int


@dataclass
class Work:
    probes: int = 0
    checks: int = 0
    hits: int = 0
    stores: int = 0


def uint(x):
    return type(x) is int and 0 <= x <= MAX_EPOCH


def priority(order):
    kind, deadline, *identity = order
    return kind, deadline is None, deadline or 0, *identity


def ordered(batch, fixed, sizes, caps):
    """Validate all rows before selection, even past a guaranteed refusal."""
    if (type(fixed) is not tuple or not fixed or type(sizes) is not tuple
            or type(caps) is not tuple or len(sizes) > 64):
        raise ValueError("fixture window or page domain")
    rows = {}
    all_needs = []

    def check(path):
        if type(path) is not tuple or len(path) != len(fixed):
            raise ValueError("incomplete lifetime")
        for claim in path:
            if (type(claim) is not Claim or type(claim.need) is not budget.Need
                    or type(claim.need.slots) is not tuple or not uint(claim.exclusive)
                    or any(type(pool) is not frozenset for pool in claim.need[1:])):
                raise ValueError("invalid claim")
            all_needs.append(claim.need)

    check(fixed)
    for item in batch:
        if (type(item) is not Request or type(item.order) is not tuple
                or len(item.order) != 6 or type(item.options) is not tuple
                or type(item.optional) is not bool):
            raise ValueError("invalid row")
        kind, deadline, *identity = item.order
        if (not uint(kind) or kind > 4 or not all(map(uint, identity))
                or (deadline is not None and not uint(deadline))):
            raise ValueError("invalid order")
        key = priority(item.order)
        if key in rows:
            raise ValueError("duplicate request")
        rows[key] = item.options
        for i, option in enumerate(item.options):
            if option is None:
                if not item.optional or i != len(item.options) - 1:
                    raise ValueError("invalid decline")
            else:
                check(option)
    budget.validate((all_needs,), sizes, budget.EMPTY, caps)
    return tuple(rows[k] for k in sorted(rows))


def oracle(batch, fixed, sizes, caps=budget.ML):
    """Cartesian alternatives. Rebuild complete window totals from the source."""
    rows = ordered(batch, fixed, sizes, caps)
    for ranks in product(*(range(len(row)) for row in rows)):
        selected = [row[i] for i, row in zip(ranks, rows) if row[i] is not None]
        for claims in zip(fixed, *selected):
            occupied = 0
            for claim in claims:
                if occupied & claim.exclusive:
                    break
                occupied |= claim.exclusive
            else:
                one_choice = tuple((c.need,) for c in claims[1:])
                if budget.oracle(one_choice, sizes, claims[0].need, caps) is not None:
                    continue
            break
        else:
            return ranks
    return None


def _pareto_dominates(old_windows, cur_windows):
    """True iff failed suffix state `old` monotonically dominates `cur` across all windows.

    `cur` is at least as hard as `old` (guaranteed to also fail the suffix) when on every
    window: cur pays >= every slot/byte cost of old, blocks a superset of old's exclusive
    bits, and has a subset of old's already-paid bank/scene pages (full u64 masks, zero
    <=6-page truncation).
    """
    for old, cur in zip(old_windows, cur_windows):
        if any(c < o for o, c in zip(old.costs, cur.costs)):
            return False
        if (cur.exclusive & old.exclusive) != old.exclusive:
            return False
        if (cur.bank & ~old.bank) or (cur.scene & ~old.scene):
            return False
    return True


def ranked(batch, fixed, sizes, caps=budget.ML, *, reuse=False, pareto=False):
    """Depth-first rank walk. Optionally remember failed suffixes per depth (exact or 4-entry Pareto ring)."""
    work = Work()
    rows = ordered(batch, fixed, sizes, caps)
    if not all(rows):
        return None, work

    def bits(pool):
        return sum(1 << page for page in pool)

    def compile_path(path):
        return tuple(State(c.need.slots, bits(c.need.bank), bits(c.need.scene), c.exclusive)
                     for c in path)

    empty = (Claim(),) * len(fixed)
    paths = tuple(tuple(compile_path(empty if p is None else p) for p in row) for row in rows)
    # For each suffix retain masks of all pages and exclusive slots it may
    # touch. Earlier private pages still consume their full byte charges.
    use_cache = reuse or pareto
    relevant = None
    if use_cache:
        relevant = [None] * (len(rows)+1)
        relevant[-1] = ((0, 0, 0),) * len(fixed)
        for i in reversed(range(len(rows))):
            masks = []
            for window, choices in enumerate(zip(*paths[i])):
                bank, scene, exclusive = relevant[i+1][window]
                for c in choices:
                    bank |= c.bank
                    scene |= c.scene
                    exclusive |= c.exclusive
                masks.append((bank, scene, exclusive))
            relevant[i] = tuple(masks)
        failed = [[] for _ in range(len(rows))] if pareto else [None] * len(rows)

    def price(mask):
        cost = 0
        while mask:
            bit = mask & -mask
            cost += sizes[bit.bit_length()-1]
            mask ^= bit
        return cost

    def extend(prior, path, depth):
        after = []
        for j, (old, item) in enumerate(zip(prior, path)):
            if old.exclusive & item.exclusive:
                return None
            counts = tuple(x+y for x, y in zip(old.costs[:5], item.costs))
            costs = counts + (old.costs[5] + price(item.bank & ~old.bank),
                              old.costs[6] + price(item.scene & ~old.scene))
            if any(x > cap for x, cap in zip(costs, caps)):
                return None
            bank = old.bank | item.bank
            scene = old.scene | item.scene
            exclusive = old.exclusive | item.exclusive
            if use_cache:
                b, s, e = relevant[depth][j]
                bank &= b
                scene &= s
                exclusive &= e
            after.append(State(costs, bank, scene, exclusive))
        return tuple(after)

    depth = 0
    n = len(paths)
    zero = (State((0,)*7, 0, 0, 0),) * len(fixed)
    stack = [None] * (n+1)
    stack[0] = extend(zero, compile_path(fixed), 0)
    if stack[0] is None:
        return None, work
    cursor = [0] * (n+1)
    while depth >= 0:
        if depth == n:
            return tuple(k-1 for k in cursor[:n]), work
        k = cursor[depth]
        if not k and use_cache:
            if pareto:
                ring = failed[depth]
                if ring:
                    work.checks += 1
                    if any(_pareto_dominates(old, stack[depth]) for old in ring):
                        work.hits += 1
                        depth -= 1
                        continue
            elif failed[depth] is not None:
                work.checks += 1
                if failed[depth] == stack[depth]:
                    work.hits += 1
                    depth -= 1
                    continue
        if k == len(paths[depth]):
            # Only an exhausted suffix licenses this entry. Never carry it
            # across a new decision, a join, a cut, a retry or a changed pin.
            if pareto:
                ring = failed[depth]
                cur = stack[depth]
                # Evict entries dominated by the stronger (easier-to-dominate) new failure, cap 4/depth.
                ring[:] = [e for e in ring if not _pareto_dominates(cur, e)]
                if len(ring) >= 4:
                    ring.pop(0)
                ring.append(cur)
                work.stores += 1
            elif reuse:
                failed[depth] = stack[depth]
                work.stores += 1
            depth -= 1
            continue
        cursor[depth] += 1
        work.probes += 1
        after = extend(stack[depth], paths[depth][k], depth+1)
        if after is not None:
            depth += 1
            stack[depth] = after
            cursor[depth] = 0
    return None, work


def request(actor, *options, optional=False):
    return Request((min(actor, 4), None, actor, 2, 3, 0), tuple(options), optional)


# The fixed scene authorizes one incoming role. Rank and submission order
# may change, but the actor, generation, producer and ordinal cannot.
ENTRY = (5, 2, 3, 0)


def entry_routes():
    # Keep the solve and exclusive slot in both windows. Stage page 4 in one.
    plain = Claim(budget.SOLVE, 4)
    extra = Claim(budget.add(budget.SOLVE, budget.clip(4)), 4)
    return (extra, plain), (plain, extra)


def pressure(*, middle=4, late=7, refuse=False, skew=False):
    """Two overlapping reservation windows around a cup handoff.

    The player's search, rider solve, both grips, Full and ClipOnly sequences,
    two rings, 8 MiB scene and 8 MiB other backing remain paid throughout.
    """
    m = budget.MIB
    base = budget.Need((1, 3, 1, 1, 2), frozenset((0, 1)), frozenset((0,)))
    fixed = (Claim(base, 3),) * 2
    sizes = [8*m, 8*m, 6*m, 6*m + int(skew), late*m]

    def both(page):
        return (Claim(budget.clip(page)),) * 2

    batch = [request(0, both(2), both(3) if refuse else (Claim(),)*2)]
    for actor in range(1, middle+1):
        p = len(sizes)
        sizes.extend((m, m + (1 << actor if skew else 0)))
        batch.append(request(actor, both(p), both(p+1)))
    batch.append(request(middle+1, *entry_routes()))
    return tuple(batch), fixed, tuple(sizes)


class Binding(NamedTuple):
    """Fixed scene and role. Revisions identify full, already checked inputs."""
    actor: int = 5
    generation: int = 2
    cast: int = 41
    profile: int = 6
    residency: int = 11
    reservations: int = 13
    crossing: int = 27
    approved: bool = True
    between_edges: bool = True
    supports: tuple = ((1, loads.FULL, True), (2, loads.FULL, True))

    def ready(self):
        return (all(map(uint, self[:7])) and self[:2] == ENTRY[:2]
                and self.approved is True and self.between_edges is True
                and type(self.supports) is tuple and len(self.supports) == 2 and all(
                    type(w) is tuple and len(w) == 3 and uint(w[0]) and uint(w[1])
                    and w[1] <= loads.FULL and type(w[2]) is bool for w in self.supports)
                and {w[0] for w in self.supports} == {1, 2}
                and loads.supports(self.supports, 2))


class Join:
    """One optional role on a live two-person scene.

    The role's entry, both grips and a separate exit are certified at cook.
    Alternative ranks name the approved routes. Cut is immediate even at rest.
    """
    def __init__(self):
        self.queue = Sequence()
        self.pending = self.member = self.exit_tick = None
        self.weight = loads.FULL
        self.retired = False

    def prepare(self, binding, batch, fixed, sizes):
        self.pending = None
        if (self.retired or self.exit_tick is not None or self.member is not None
                or not 0 < self.queue.epoch < MAX_EPOCH or type(binding) is not Binding
                or not binding.ready()):
            return None
        batch = tuple(batch)
        rank, _ = ranked(batch, fixed, sizes, reuse=True)
        if rank is None:
            return None
        joins = [r for r in batch if r.order[2:4] == (binding.actor, binding.generation)]
        if len(joins) != 1:
            return None
        row = joins[0]
        key = priority(row.order)
        position = sum(priority(r.order) < key for r in batch)
        if row.order[2:] != ENTRY or row.options[rank[position]] not in entry_routes():
            return None
        self.pending = binding, self.queue.epoch, self.queue.interval, rank
        return self.pending

    def commit(self, proposal, current):
        if proposal is None or proposal is not self.pending:
            return False
        self.pending = None
        binding, epoch, interval, rank = proposal
        if (type(current) is not Binding or not current.ready() or current != binding
                or (self.queue.epoch, self.queue.interval) != (epoch, interval)):
            return False
        self.member = binding.actor, binding.generation, rank
        self.queue.cut()  # publish cast and advance the private Q20 epoch together
        return True

    def stop(self, ticket, crossing):
        """Acknowledge each valid stop, start the authored release only once."""
        if ticket.command != "stop_scene":
            raise ValueError("expected authored stop")
        count = len(self.queue.applied)
        self.queue.drain(ticket, crossing)
        if len(self.queue.applied) > count and self.exit_tick is None:
            self.exit_tick = 0
            self.pending = None

    def tick(self):
        if self.retired or self.exit_tick is None:
            return
        self.exit_tick += 1
        u = min(1, self.exit_tick/6)
        target = loads.quantize(loads.f32(1 - u*u*(3-2*u)))
        self.weight = loads.limit(self.weight, target)
        if self.weight == 0:
            self.cut()

    def cut(self):
        if not self.retired:
            self.weight = 0
            self.pending = self.member = None
            self.retired = True
            self.queue.cut(retire=True)


class JoinedAdmission(unittest.TestCase):
    def compare(self, *case):
        expected = oracle(*case)
        for reuse, pareto in ((False, False), (True, False), (False, True)):
            self.assertEqual(ranked(*case, reuse=reuse, pareto=pareto)[0], expected)
        return expected

    def test_first_complete_vector_through_both_windows(self):
        for refuse, late, counts in ((False, 7, (69, 17)), (True, 7, (126, 12)),
                                     (False, 6, (6, 6))):
            case = pressure(refuse=refuse, late=late)
            expected = None if refuse else (int(late == 7), 0, 0, 0, 0, 0)
            self.assertEqual(self.compare(*case), expected)
            self.assertEqual(tuple(ranked(*case, reuse=r)[1].probes for r in (False, True)), counts)
            batch, fixed, sizes = case
            self.assertEqual(ranked(reversed(batch), fixed, sizes, reuse=True)[0], expected)
            if late == 7:
                # The exact search/solve and conditional page bounds in
                # either single window still admit the highest player rank.
                for j in range(2):
                    rows = tuple(tuple(p[j].need for p in r.options) for r in batch)
                    rank, _ = budget.ranked(rows, sizes, fixed[j].need, exact_pair=True,
                                            search_screen=budget.SearchScreen())
                    self.assertEqual(rank, (0, 0, 0, 0, 0, 1-j))

    def test_distinct_prefix_totals_force_full_walk(self):
        case = pressure(refuse=True, skew=True)
        self.assertIsNone(self.compare(*case))
        _, work = ranked(*case, reuse=True)
        self.assertEqual((work.probes, work.hits), (126, 0))
        # Canonical AK19 4-entry full-u64 monotone Pareto dominance ring cuts skewed refusal 126 -> 12 (-90.5%).
        res, pwork = ranked(*case, pareto=True)
        self.assertIsNone(res)
        self.assertEqual(pwork.probes, 12)
        self.assertGreater(pwork.hits, 0)
        # Soundness check with >6 shared pages (8 pages): Pareto ring never drops page #7's identity.
        empty = (Claim(),)
        sizes_8 = (1,) * 8
        caps_8 = budget.ML[:-2] + (1, 1)
        p7 = (Claim(budget.clip(7)),)
        p6 = (Claim(budget.clip(6)),)
        self.assertEqual(
            self.compare((request(1, p6, p7), request(2, p7)), empty, sizes_8, caps_8),
            (1, 0),
        )

    def test_projection_keeps_reusable_pages_exclusions_and_all_charges(self):
        empty = (Claim(),)
        a, b = (Claim(budget.clip(0)),), (Claim(budget.clip(1)),)
        # Same bytes paid, but only the second choice shares the later page.
        caps = budget.ML[:-2] + (1, 1)
        self.assertEqual(self.compare((request(1, a, b), request(2, b)), empty, (1, 1), caps), (1, 0))
        # A private page never recurs. Its charge must still survive.
        self.assertEqual(self.compare((request(1, a, empty), request(2, b)), empty, (1, 1), caps), (1, 0))
        # Equal bank and scene totals, but the two pools reuse different ranges.
        one = budget.add(budget.clip(0), budget.clip(1, False))
        two = budget.add(budget.clip(1), budget.clip(0, False))
        rows = request(1, (Claim(one),), (Claim(two),)), request(2, b)
        self.assertEqual(self.compare(rows, empty, (1, 1), budget.ML[:-2]+(2, 1)), (1, 0))
        hand = (Claim(exclusive=8),)
        self.assertEqual(self.compare((request(1, hand, empty), request(2, hand)), empty, ()), (1, 0))

    def test_decline_only_optional_and_retirement_still_occupies_a_ring(self):
        retiring = budget.Need((0, 0, 0, 0, 1))
        base = Claim(budget.add(budget.FULL, retiring))
        opening = (Claim(budget.CLIP),)
        optional = request(4, opening, None, optional=True)
        self.assertEqual(self.compare((optional,), (base,), ()), (1,))
        self.assertIsNone(self.compare((request(4, opening),), (base,), ()))
        self.assertEqual(self.compare((optional,), (Claim(budget.FULL),), ()), (0,))
        for bad in (request(4, opening, None), request(4, None, opening, optional=True),
                    request(4, opening, ()), request(4, opening, (Claim(exclusive=True),)),
                    request(4, opening, (Claim(budget.Need([0]*5)),))):
            with self.assertRaises(ValueError):
                ranked((bad,), (base,), (), reuse=True)
        with self.assertRaises(ValueError):
            ranked((optional, optional), (base,), (), reuse=True)

    def test_handoff_spends_the_zero_crossing_update_once(self):
        # One proven slot for the heel and ball of a single foot. Each bit
        # here claims the update on that tick, even when it ends at zero.
        horizon = 13
        old = Join()
        old.exit_tick = 0
        fixed = []
        for _ in range(horizon):
            fixed.append(Claim(exclusive=int(old.weight > 0)))
            old.tick()
        self.assertEqual([c.exclusive for c in fixed], [1]*7 + [0]*6)
        # A new track may be bound at zero after retirement. Starting its
        # six positive steps on tick 7 would spend that tick twice.
        early = (Claim(),)*6 + (Claim(exclusive=1),)*7
        legal = (Claim(),)*7 + (Claim(exclusive=1),)*6
        self.assertEqual(self.compare((request(1, early, legal),), tuple(fixed), ()), (1,))
        self.assertIsNone(self.compare((request(1, early),), tuple(fixed), ()))
        ramp = loads.fixed(0, loads.FULL, 6)
        self.assertLess(ramp[12-7], loads.FULL)
        self.assertEqual(ramp[13-7], loads.FULL)

    def test_cross_window_oracle_and_priority(self):
        rng = Random(719)
        for _ in range(512):
            count = rng.randrange(1, 4)

            def path():
                def one():
                    p = rng.randrange(4)
                    extra = budget.clip(p, bool(rng.randrange(2)))
                    cost = rng.choice((budget.SEARCH, budget.SOLVE, budget.EMPTY))
                    return Claim(budget.add(cost, extra), rng.choice((0, 0, 1, 2, 4)))
                return tuple(one() for _ in range(count))

            batch = tuple(request(i, path(), path(), None, optional=True) if i % 2 else
                          request(i, path(), path()) for i in range(3))
            self.compare(batch, (Claim(),)*count, (1, 2, 3, 4), (2, 2, 1, 1, 2, 7, 5))
        path = (Claim(exclusive=1),)
        late = request(4, path, None, optional=True)
        early = late._replace(order=(4, MAX_EPOCH, 5, 2, 3, 0))
        for batch in ((late, early), (early, late)):
            self.assertEqual(self.compare(batch, (Claim(),), ()), (0, 1))


class RoleBoundary(unittest.TestCase):
    def test_clip_request_cannot_stand_in_for_the_incoming_role(self):
        batch, fixed, sizes = pressure()
        stage = Join()
        binding = Binding()
        self.assertIsNone(stage.prepare(Binding(actor=3), batch, fixed, sizes))
        entrant = batch[-1]
        extra, plain = entrant.options[0]
        for replacement in (
                entrant._replace(order=(*entrant.order[:4], 4, 0)),
                entrant._replace(order=(*entrant.order[:5], 1)),
                entrant._replace(options=batch[3].options),
                entrant._replace(options=((plain, plain),)),
                entrant._replace(options=((extra, plain._replace(exclusive=0)),)),
                entrant._replace(options=((extra, plain._replace(need=budget.EMPTY)),))):
            rows = batch[:-1] + (replacement,)
            self.assertIsNotNone(ranked(rows, fixed, sizes)[0])
            self.assertIsNone(stage.prepare(binding, rows, fixed, sizes))
        self.assertEqual((stage.member, stage.pending, stage.queue.epoch), (None, None, 1))

    def test_only_the_two_required_supports_may_witness_entry(self):
        first, second = Binding().supports
        case = pressure()
        stage = Join()
        for witnesses in ((first, (99, loads.FULL, True)),
                          (first, (2, 0, False), second), (first, second, second)):
            bad = Binding(supports=witnesses)
            self.assertIsNone(stage.prepare(bad, *case))
            ticket = stage.prepare(Binding(), *case)
            self.assertIsNotNone(ticket)
            self.assertFalse(stage.commit(ticket, bad))
            self.assertEqual((stage.member, stage.pending, stage.queue.epoch), (None, None, 1))
        reversed_pair = Binding(supports=(second, first))
        self.assertTrue(stage.commit(stage.prepare(reversed_pair, *case), reversed_pair))

    def test_approved_optional_entry_or_decline_with_shuffled_requests(self):
        stage = Join()
        binding = Binding()
        batch, fixed, sizes = pressure()
        role = batch[-1]
        # Move the entrant ahead of the other requests, then submit last.
        role = role._replace(order=(0, 99, *role.order[2:]), optional=True)
        blocked = (Claim(exclusive=1),)*2
        for options in ((blocked, None), (blocked,) + role.options + (None,)):
            rows = (*reversed(batch[:-1]), role._replace(options=options))
            pending = stage.prepare(binding, rows, fixed, sizes)
            if len(options) == 2:
                self.assertIsNone(pending)
                self.assertEqual((stage.queue.epoch, stage.member), (1, None))
            else:
                self.assertTrue(stage.commit(pending, binding))
                self.assertEqual(stage.member[2][0], 1)

    def test_clip_only_return_requires_complete_preroll_before_exposure(self):
        # This entry requires the second support on the first displayed
        # pose. Other already eligible supports are held independently.
        stage = Join()
        case = pressure()
        samples = loads.fixed(0, loads.FULL, 12)
        for tick, weight in enumerate(samples):
            current = Binding(supports=((1, loads.FULL, True), (2, weight, True)))
            proposal = stage.prepare(current, *case)
            if tick < 12:
                self.assertIsNone(proposal)
                self.assertIsNone(stage.member)
                self.assertEqual(stage.queue.epoch, 1)
            else:
                self.assertTrue(stage.commit(proposal, current))
        self.assertEqual(stage.queue.epoch, 2)

    def test_late_join_revalidates_all_facts_and_supersedes_old_ticket(self):
        binding = Binding()
        case = pressure()
        for field in binding._fields[:7]:
            stage = Join()
            ticket = stage.prepare(binding, *case)
            self.assertIsNotNone(ticket)
            changed = binding._replace(**{field: getattr(binding, field)+1})
            self.assertFalse(stage.commit(ticket, changed))
            self.assertFalse(stage.commit(ticket, binding))
            self.assertEqual((stage.queue.epoch, stage.member), (1, None))
        for change in (dict(approved=False), dict(between_edges=False), dict(actor=2),
                       dict(supports=(binding.supports[0],)*2),
                       dict(supports=(binding.supports[0], (2, loads.FULL-1, True)))):
            stage = Join()
            self.assertIsNone(stage.prepare(binding._replace(**change), *case))
            self.assertEqual(stage.queue.epoch, 1)
        stage = Join()
        old = stage.prepare(binding, *case)
        current = stage.prepare(binding, *case)
        self.assertEqual(old, current)
        self.assertFalse(stage.commit(old, binding))
        self.assertTrue(stage.commit(current, binding))
        self.assertFalse(stage.commit(current, binding))
        self.assertEqual(stage.member, (5, 2, (1, 0, 0, 0, 0, 0)))
        self.assertEqual(stage.queue.epoch, 2)

    def test_aba_cut_and_epoch_exhaustion_during_hold(self):
        binding = Binding()
        stage = Join()
        self.assertIsNone(stage.prepare(binding, *pressure(refuse=True)))
        self.assertEqual(stage.queue.epoch, 1)
        pending = stage.prepare(binding, *pressure())
        stage.queue.cut()
        stage.queue.cut()
        self.assertFalse(stage.commit(pending, binding))
        stage.queue.epoch = MAX_EPOCH
        self.assertIsNone(stage.prepare(binding, *pressure()))
        stage.cut()
        self.assertEqual((stage.weight, stage.queue.epoch, stage.member), (0, 0, None))

    def test_pre_join_commands_and_repeated_authored_stop(self):
        binding = Binding()
        for pumps in ((1,)*7, (0, 4, 0, 3), (2, 2, 2, 1)):
            stage = Join()
            q = stage.queue
            stale = q.enqueue("stop_scene", (1, 1, 26, 0), (1, 1))
            self.assertTrue(stage.commit(stage.prepare(binding, *pressure()), binding))
            stage.stop(stale, (27, 90))
            self.assertEqual(q.dispatch(stale), ("stale_handle", None))
            self.assertIsNone(stage.exit_tick)
            first = q.enqueue("stop_scene", (1, 1, 28, 0), (2, 1))
            stage.stop(first, (28, 91))
            self.assertEqual(q.dispatch(first), (91, (2, 1)))
            for count in pumps:
                for _ in range(count):
                    if stage.exit_tick == 3:
                        retry = q.enqueue("stop_scene", (1, 1, 31, 0), (2, 1))
                        stage.stop(retry, (31, 94))
                        self.assertEqual(q.dispatch(retry), (94, (2, 1)))
                        self.assertEqual(stage.exit_tick, 3)
                    stage.tick()
                    self.assertEqual(q.occupied, stage.exit_tick < 7)
                    if stage.exit_tick < 7:
                        self.assertGreater(stage.weight, 0)
                        self.assertIsNotNone(stage.member)
            self.assertEqual((stage.exit_tick, stage.weight, q.epoch), (7, 0, 3))
            self.assertIsNone(stage.member)

    def test_stop_and_revocation_preempt_pending_join_without_advancing(self):
        binding = Binding()
        for revoke in (False, True):
            stage = Join()
            pending = stage.prepare(binding, *pressure())
            if revoke:
                stage.cut()
                self.assertEqual(stage.weight, 0)
            else:
                ticket = stage.queue.enqueue("stop_scene", (1, 1, 27, 0), (1, 1))
                stage.stop(ticket, (27, 91))
                self.assertEqual(stage.weight, loads.FULL)
            self.assertFalse(stage.commit(pending, binding))
            self.assertIsNone(stage.member)

    def test_regrant_does_not_resurrect_a_prepared_join_or_old_ack(self):
        stage, binding = Join(), Binding()
        pending = stage.prepare(binding, *pressure())
        q = stage.queue
        old = q.enqueue("set_scene_tempo", (1, 1, 26, 0), (1, 1))
        q.drain(old, (26, 90))
        q.interval += 1
        self.assertFalse(stage.commit(pending, binding))
        self.assertIsNone(q.dispatch(old))
        fresh = stage.prepare(binding, *pressure())
        self.assertTrue(stage.commit(fresh, binding))
        stage.cut()
        self.assertEqual((stage.weight, stage.member, q.epoch), (0, None, 3))


def benchmark():
    """Compare both complete Python decisions, including all per-call setup."""
    from statistics import median
    from time import process_time_ns
    import gc
    import tracemalloc

    for label, case in (("fit", pressure(late=6)), ("backtrack", pressure()),
                        ("refuse", pressure(refuse=True)), ("skew", pressure(refuse=True, skew=True))):
        expected = oracle(*case)
        elapsed = [[], []]
        for repeat in range(7):
            for reuse in (repeat % 2, 1 - repeat % 2):
                start = process_time_ns()
                for _ in range(64):
                    result, _ = ranked(*case, reuse=bool(reuse))
                elapsed[reuse].append((process_time_ns()-start) / 64_000)
                if result != expected:
                    raise AssertionError("different complete choice")
        for reuse in (False, True):
            gc.collect()
            tracemalloc.start()
            try:
                _, work = ranked(*case, reuse=reuse)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            print(label, "projected" if reuse else "direct", work,
                  "process us", round(median(elapsed[reuse]), 2), "traced B", peak)


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
