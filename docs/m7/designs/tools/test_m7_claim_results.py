"""Offline S70/S78 arbitration and delivery oracle. IDs and handle maps are fixtures."""
from struct import Struct
from typing import NamedTuple
import unittest


MOUNT, DISMOUNT, RESERVE = 1, 2, 3
RESULT = {MOUNT: "mount_result", DISMOUNT: "mount_result", RESERVE: "affordance_result"}
CHANGE = {MOUNT: "mount_change", DISMOUNT: "mount_change", RESERVE: "affordance_claimed"}
# Synthetic (kind, bit, producer) triples. No public bit allocation implied.
TAGS = {"mount_result": (21, 31, 41), "mount_change": (22, 32, 41),
        "affordance_result": (23, 33, 42), "affordance_claimed": (24, 34, 42)}
COMMAND_ID = {MOUNT: 0x101, DISMOUNT: 0x102, RESERVE: 0x103}
# Fixture declarations include a high ordinal to exercise unsigned wire conversion.
SEATS = {11: (2,), 20: (2, 3)}
SLOTS = {30: (4, 65535)}
COMMAND = Struct("<BBHQQHH")
DEFERRED = Struct("<HHIQQQ")
LIVE = Struct("<HHIIIQQ")
CHANGED = Struct("<HHIQQII")  # the IDL order: two subjects, the seat or slot and a zero word
PRIVATE = Struct("<32sQQQQIIQQHHHHQQQQ")
A, B, C = (7, 1), (8, 1), (9, 1)  # issuer or recipient and instance revision


class Binding(NamedTuple):
    scope: tuple
    event: str
    key: int
    declaration: int
    grant: int = 1
    priority: int = 1  # critical, gameplay, flavor

    def order(self):
        return self.priority, self.scope[0], self.declaration


class Claim(NamedTuple):
    op: int
    actor: int
    target: int
    index: int
    key: int

    def cells(self):
        if self.op == RESERVE:
            return (("object", self.target, self.index),)
        return ("seat", self.target, self.index), ("rider", self.actor)

    def expected(self, attached):
        if not attached:
            return (None,) * len(self.cells())
        return (self.actor,) if self.op == RESERVE else (self.actor, self.cells()[0])

    def valid(self):
        if (any(type(v) is not int for v in self) or self.op not in RESULT
                or self.actor not in (11, 12, 20)
                or any(not 0 <= v < 65536 for v in (self.key, self.index))):
            return False
        if self.op == RESERVE:
            return self.index in SLOTS.get(self.target, ())
        return self.actor != self.target and self.index in SEATS.get(self.target, ())


class Group(NamedTuple):
    rank: int  # canonical S3 order, independent of arrival
    issuer: tuple
    claims: tuple
    local_ok: bool = True


class Notice(NamedTuple):
    origin: tuple  # control, gameplay, producer sequence
    route: Binding
    claim: Claim
    accepted: bool
    invalidated: bool = False

    def occurrence(self):
        control, _, sequence = self.origin
        return control, TAGS[self.route.event][2], sequence

    def pointer(self):
        kind, bit, producer = TAGS[self.route.event]
        return DEFERRED.pack(0x8000 | kind, bit, producer, *self.origin)

    def save_result(self):
        # The private result's issuer is its only permitted recipient.
        r, q = self.route, self.claim
        if r.event != RESULT[q.op] or r.key != q.key:
            raise ValueError("wrong result binding")
        return PRIVATE.pack(self.pointer(), *r.scope, *r.scope, r.declaration, r.grant,
                            q.actor, q.target, q.op, q.key, q.index, self.accepted,
                            self.invalidated, 0, 0, 1)  # invalidation, reserved, cursor, schema

    @classmethod
    def restore_result(cls, pointer, record, source):
        if len(record) != PRIVATE.size:
            raise ValueError("invalid owner record size")
        (ref, issuer, rev, receiver, version, decl, grant, actor, target, op, key, index,
         accepted, invalidated, reserved, cursor, schema) = PRIVATE.unpack(record)
        if (ref != pointer or (issuer, rev) != (receiver, version) or op not in RESULT
                or accepted > 1 or invalidated > accepted or reserved or cursor or schema != 1):
            raise ValueError("inconsistent owner record")
        route = Binding((issuer, rev), RESULT[op], key, decl, grant, source.route.priority)
        row = cls(DEFERRED.unpack(ref)[3:], route, Claim(op, actor, target, index, key),
                  bool(accepted), bool(invalidated))
        if row.pointer() != ref:
            raise ValueError("wrong event or producer")
        if not row.claim.valid() or row != source:
            raise ValueError("owner record disagrees with frozen arbitration")
        return row


def restore_results(sources, pointers, records):
    """Use independent arbitration receipts as the fixture's trusted source registry."""
    registry = {n.pointer(): n for n in sources}
    if (len(sources) != len(registry) or len(sources) > 14 or len(records) != len(sources)
            or len(pointers) != len(sources) or set(pointers) != set(registry)):
        raise ValueError("inconsistent result references")
    pending = [Notice.restore_result(p, record, registry[p]) for p, record in zip(pointers, records)]
    return freeze(pending)


def freeze(pending):
    """A result is private. A change can have several deliveries for one occurrence."""
    if len(pending) > 14:
        raise ValueError("too many deliveries")
    events, declarations, keys, results = {}, set(), set(), set()
    for n in pending:
        r, q = n.route, n.claim
        if not q.valid() or r.event not in TAGS or (n.invalidated and not n.accepted):
            raise ValueError("malformed notice")
        event = n.occurrence()
        payload = n.origin, r.event, q, n.accepted, n.invalidated
        destination = event, r.scope[0], r.declaration
        if events.setdefault(event, payload) != payload or destination in declarations:
            raise ValueError("ambiguous occurrence or duplicate declaration")
        declarations.add(destination)
        if r.event == RESULT[q.op]:
            token = r.scope, q.key
            if r.key != q.key or token in keys or event in results:
                raise ValueError("duplicate or misdirected private result")
            keys.add(token)
            results.add(event)
        elif r.event != CHANGE[q.op] or not n.accepted or n.invalidated:
            raise ValueError("invalid change")
    return tuple(sorted(pending, key=lambda n: (n.occurrence(), n.route.order())))


class World(NamedTuple):
    control: int = 1
    gameplay: int = 1
    sequence: int = 1
    cells: tuple = ()  # live cell -> owner
    pending: tuple = ()
    writes: tuple = ()  # companion script writes in each successful group


def relation(cells, q):
    return tuple(cells.get(k) for k in q.cells())


def transition(cells, q, *, expire=False):
    release = q.op == DISMOUNT or expire
    if (expire and q.op != RESERVE) or relation(cells, q) != q.expected(release):
        return False
    if q.op == MOUNT:
        support, visited = q.target, {q.actor}
        while support not in visited:
            visited.add(support)
            seat = cells.get(("rider", support))
            if seat is None:
                break
            support = seat[1]
        else:
            return False
    for cell, owner in zip(q.cells(), q.expected(not release)):
        if release:
            del cells[cell]
        else:
            cells[cell] = owner
    return True


def invalidate(pending, touched):
    # Only a committed transition may invalidate a previously accepted postcondition.
    return [n._replace(invalidated=True) if n.accepted and n.route.event == RESULT[n.claim.op]
            and not touched.isdisjoint(n.claim.cells()) else n for n in pending]


def native_transition(world, q, *, expire=False):
    cells = dict(world.cells)
    if not transition(cells, q, expire=expire):
        raise ValueError("illegal native transition")
    return world._replace(cells=tuple(cells.items()),
                          pending=tuple(invalidate(world.pending, set(q.cells()))))


def handles(view, scope, q):
    return tuple(view.get((scope, subject), 0) for subject in (q.actor, q.target))


def deliver(world, routes, view, cells, quarantined=()):
    # One visible input per recipient and occurrence, even for several declarations.
    visible = {}
    for row in freeze(world.pending):
        r, q = row.route, row.claim
        if r not in routes or r.scope in quarantined:
            continue
        subjects = handles(view, r.scope, q)
        change = r.event == CHANGE[q.op]
        if change and not all(subjects):
            continue
        batch = visible.setdefault(r.scope, {})
        ordinal = batch.setdefault(row.occurrence(), len(batch))
        kind, bit, _ = TAGS[r.event]
        if change:
            # A rider who left has no mount, so the event needs no operation.
            actor, target = subjects
            yield r, CHANGED.pack(kind, bit, ordinal, actor, 0 if q.op == DISMOUNT else target, q.index, 0)
        else:
            current = (row.accepted and not row.invalidated and all(subjects)
                       and relation(cells, q) == q.expected(q.op != DISMOUNT))
            flags = q.op | (row.accepted << 8) | (current << 9) | (q.index << 16)
            yield r, LIVE.pack(kind, bit, ordinal, q.key, flags, *subjects)


def step(world, groups, routes, view, *, commands=0, held=0, backing=14 * 128,
         paused=False, abort=False, serial_view=None, manifest=None, quarantined=()):
    """One fixed audience slice. held covers external net and mandatory demand.
    backing is a logical result quota. Physical backing is guaranteed before the step.
    """
    if paused:
        return world._replace(control=world.control + 1), ()
    if manifest is None:
        manifest = routes
    groups = sorted(groups, key=lambda group: group.rank)
    if len({g.rank for g in groups}) != len(groups):
        raise ValueError("ambiguous S3 rank")
    routes = frozenset(routes)
    if (not routes.issubset(manifest)
            or len({(r.scope[0], r.declaration) for r in manifest}) != len(manifest)):
        raise ValueError("ambiguous or unregistered route")
    # Index the complete signed manifest once. Revocation affects eligibility
    # only. Filtering the index itself could leak hidden listeners via capacity.
    by_key, changes = {}, {}
    for binding in manifest:
        if binding.event in CHANGE.values():
            changes.setdefault(binding.event, []).append(binding)
        else:
            key = binding.scope, binding.event, binding.key
            by_key.setdefault(key, []).append(binding)
    opening = dict(world.cells)
    callbacks = tuple(deliver(world, routes, view, opening, quarantined))
    # Only guaranteed retirements may fund successors. Keys stay busy through commit.
    results = [n for n in world.pending if n.route.event == RESULT[n.claim.op]]
    busy = {(n.route.scope, n.claim.key) for n in results}
    pending = [n for n in results if n.route in routes and n.route.scope in quarantined]
    held += len(pending)
    backing -= PRIVATE.size * len(pending)
    if held > 14 or backing < 0:
        raise ValueError("unfunded prior obligations")
    admitted = []
    for g in groups:
        if g.issuer in quarantined or not g.claims:
            continue
        plan, keys = [], set()
        for q in g.claims:
            if not q.valid():
                break
            token = g.issuer, q.key
            subjects = handles(view, g.issuer, q)
            matches = by_key.get((g.issuer, RESULT[q.op], q.key), ())
            if (len(matches) != 1 or matches[0] not in routes
                    or token in busy or token in keys or not all(subjects)
                    or relation(opening, q) != q.expected(q.op == DISMOUNT)):
                break
            command = COMMAND.pack(1, 0, COMMAND_ID[q.op], *subjects, q.index, q.key)
            listeners = changes.get(CHANGE[q.op], ())
            keys.add(token)
            plan.append((command, q, matches[0], listeners))
        credits = sum(1 + len(item[3]) for item in plan)
        if (not g.local_ok or len(plan) != len(g.claims) or held + credits > 14
                or commands + len(plan) > 32 or backing < PRIVATE.size * len(plan)):
            continue
        held += credits
        commands += len(plan)
        backing -= PRIVATE.size * len(plan)
        busy.update(keys)
        admitted.append((g, plan))

    if serial_view is None:
        serial_view = view
    cells, writes, sequence = opening.copy(), world.writes, world.sequence
    for g, plan in admitted:
        trial = cells.copy()
        accepted = all(
            COMMAND.unpack(command) == (1, 0, COMMAND_ID[q.op],
                                        *handles(serial_view, g.issuer, q), q.index, q.key)
            and relation(trial, q) == relation(opening, q) and transition(trial, q)
            for command, q, _, _ in plan)
        if accepted:
            cells, writes = trial, writes + (g.rank,)
            pending = invalidate(pending, {cell for _, q, _, _ in plan for cell in q.cells()})
        # Reserve through the fence. Never recycle hidden or unsuccessful deliveries here.
        for _, q, result, listeners in plan:
            pending.append(Notice((world.control, world.gameplay, sequence), result, q, accepted))
            sequence += 1
            if accepted:
                origin = world.control, world.gameplay, sequence
                pending.extend(Notice(origin, r, q, True) for r in listeners
                               if r in routes and all(handles(view, r.scope, q))
                               and all(handles(serial_view, r.scope, q)))
                sequence += 1
    if abort:
        return world, ()
    return World(world.control + 1, world.gameplay + 1, sequence,
                 tuple(cells.items()), freeze(pending), writes), callbacks


M = Claim(MOUNT, 11, 20, 2, 7)
F = Claim(RESERVE, 12, 30, 4, 8)
D = M._replace(op=DISMOUNT)
VIEW = {(scope, subject): subject + 100 * scope[0] for scope in (A, B, C)
        for subject in (11, 12, 20, 30)}
ROUTES = tuple(Binding(scope, RESULT[q.op], q.key, q.op) for scope in (A, B) for q in (M, F))


def run(world=World(), claims=(M,), routes=ROUTES, **kwargs):
    return step(world, (Group(1, A, claims),), routes, VIEW, **kwargs)[0]


class ClaimResults(unittest.TestCase):
    def test_visible_occurrences_before_priority_scope_and_declaration(self):
        # Input order, gameplay clock, producer sequence and declaration order all disagree.
        opening = World(2**34, 2**32, 2**40)
        claims = (F._replace(index=65535), M)
        critical = Binding(C, "mount_change", 0, 6, priority=0)
        first = Binding(A, "mount_change", 0, 5)
        second = first._replace(declaration=8)
        last = Binding(B, "mount_change", 0, 4)
        cafe = Binding(C, "affordance_claimed", 0, 9)
        routes = ROUTES + (last, second, first, cafe, critical)
        staged = run(opening, claims, routes)
        self.assertEqual(staged, run(opening, claims, routes[::-1]))
        self.assertEqual(len({n.pointer() for n in staged.pending[1:5]}), 1)
        done, calls = step(staged, (), routes, VIEW)
        reversed_rows = staged._replace(pending=staged.pending[::-1])
        self.assertEqual(step(reversed_rows, (), routes[::-1], VIEW), (done, calls))
        self.assertEqual([(r, LIVE.unpack(data)[2]) for r, data in calls],
                         [(ROUTES[0], 0), (critical, 0), (first, 1), (second, 1),
                          (last, 0), (ROUTES[1], 2), (cafe, 1)])
        self.assertEqual(LIVE.unpack(calls[-2][1])[4], 0xffff0303)
        hidden = VIEW.copy()
        del hidden[C, M.target]
        _, filtered = step(staged, (), routes[1:], hidden)
        self.assertEqual([(r, LIVE.unpack(data)[2]) for r, data in filtered],
                         [(first, 0), (second, 0), (last, 0), (ROUTES[1], 1), (cafe, 0)])
        detached = run(done, (D,), routes)
        _, calls = step(detached, (), routes, VIEW)
        self.assertEqual(CHANGED.unpack(calls[1][1])[2:], (0, VIEW[calls[1][0].scope, D.actor], 0, D.index, 0))

    def test_a_hidden_or_lost_mount_is_never_a_dismount(self):
        """An absent mount says that the rider left, so a listener that cannot see both subjects gets no change."""
        listener = Binding(C, "mount_change", 0, 5)
        routes = ROUTES + (listener,)

        def changes(world, view=VIEW):
            return [CHANGED.unpack(data)[3:6] for r, data in step(world, (), routes, view)[1] if r == listener]
        attached = run(routes=routes)
        rider, mount = handles(VIEW, C, M)
        for opening, q, want in ((World(), M, (rider, mount, M.index)),
                                 (step(attached, (), routes, VIEW)[0], D, (rider, 0, D.index))):
            group = Group(1, A, (q,)),
            staged = step(opening, group, routes, VIEW)[0]
            self.assertEqual(changes(staged), [want])
            for subject in (M.actor, M.target):
                hidden = VIEW.copy()
                del hidden[C, subject]
                self.assertEqual(changes(staged, hidden), [])  # at delivery
                self.assertEqual(changes(step(opening, group, routes, hidden)[0]), [])  # at the opening
                self.assertEqual(changes(step(opening, group, routes, VIEW, serial_view=hidden)[0]), [])  # at the commit

    def test_release_of_a_slot_sends_no_event(self):
        cafe = Binding(C, "affordance_claimed", 0, 9)
        staged = run(claims=(F,), routes=ROUTES + (cafe,))
        taken, calls = step(staged, (), ROUTES + (cafe,), VIEW)
        self.assertEqual([r for r, _ in calls], [ROUTES[1], cafe])
        free = native_transition(taken, F, expire=True)
        self.assertEqual((free.cells, free.pending, step(free, (), ROUTES + (cafe,), VIEW)[1]), ((), (), ()))

    def test_ambiguous_ranks_and_duplicate_deliveries_fail_closed(self):
        groups = Group(1, A, (M,)), Group(1, B, (M,))
        for order in (groups, groups[::-1]):
            with self.assertRaises(ValueError):
                step(World(), order, ROUTES, VIEW)
        win = run()
        row, = win.pending
        for duplicate in (row, row._replace(route=ROUTES[2]),
                          row._replace(origin=(2, 2, 1)), row._replace(accepted=False)):
            with self.assertRaises(ValueError):
                step(win._replace(pending=(row, duplicate)), (), ROUTES, VIEW)

    def test_pinned_fanout_hides_other_audiences_admission(self):
        listener = Binding(C, "mount_change", 0, 5)
        manifest = ROUTES + (listener,)
        groups = Group(1, A, (M,)), Group(2, A, (F,))
        for held, writes in ((13, (2,)), (12, (1,)), (11, (1, 2))):
            traces = []
            for absent in (None, M.actor, M.target, "revoked"):
                view = VIEW.copy()
                if absent in (M.actor, M.target):
                    del view[C, absent]
                active = ROUTES if absent == "revoked" else manifest
                staged, _ = step(World(), groups, active, view, held=held, manifest=manifest)
                self.assertEqual(staged.writes, writes)
                # Restoring visibility cannot create a previously unauthorized change.
                _, calls = step(staged, (), manifest, VIEW)
                self.assertEqual(any(r == listener for r, _ in calls), absent is None and held < 13)
                traces.append((staged.cells, tuple(call for call in calls if call[0].scope == A)))
            self.assertEqual(traces, [traces[0]] * len(traces))

    def test_quarantined_result_consumes_credit_until_guaranteed_retirement(self):
        staged = run(claims=(F,))
        contender = Group(2, B, (M,)),
        blocked, calls = step(staged, contender, ROUTES, VIEW, held=13, quarantined=(A,))
        self.assertEqual((blocked.pending, blocked.writes, calls), (staged.pending, (1,), ()))
        self.assertEqual(step(blocked, contender, ROUTES, VIEW, held=13, abort=True), (blocked, ()))
        retired, calls = step(blocked, contender, ROUTES, VIEW, held=13)
        self.assertEqual((retired.writes, calls[0][0]), ((1, 2), ROUTES[1]))
        canceled, calls = step(blocked, contender, ROUTES[2:], VIEW, held=13, quarantined=(A,))
        self.assertEqual((canceled, calls), (retired, ()))
        # A surviving older producer 42 comes before a newer producer 41.
        overlap, _ = step(staged, contender, ROUTES, VIEW, held=12, quarantined=(A,))
        _, calls = step(overlap, (), ROUTES, VIEW)
        self.assertEqual([r for r, _ in calls], [ROUTES[1], ROUTES[2]])

    def test_only_committed_group_invalidates_quarantined_result(self):
        attached = run()
        groups = Group(2, B, (D, F)),
        lost = VIEW.copy()
        del lost[B, F.target]
        denied, _ = step(attached, groups, ROUTES, VIEW, quarantined=(A,), serial_view=lost)
        self.assertEqual((denied.cells, denied.pending[0]), (attached.cells, attached.pending[0]))
        self.assertEqual(step(attached, groups, ROUTES, VIEW, quarantined=(A,), abort=True),
                         (attached, ()))
        released, _ = step(attached, groups, ROUTES, VIEW, quarantined=(A,))
        prior = released.pending[0]
        self.assertTrue(prior.invalidated)
        with self.assertRaises(ValueError):
            Notice.restore_result(prior.pointer(), attached.pending[0].save_result(), prior)
        _, calls = step(native_transition(released, M), (), ROUTES, VIEW)
        self.assertEqual(LIVE.unpack(calls[0][1])[4], 0x20101)

    def test_reciprocal_support_cycle_rejected_against_prefix(self):
        inverse = M._replace(actor=M.target, target=M.actor)
        groups = Group(1, A, (M,)), Group(2, B, (inverse,))
        staged, _ = step(World(), groups, ROUTES, VIEW)
        self.assertEqual((staged.cells, staged.writes), (run().cells, (1,)))
        self.assertEqual([n.accepted for n in staged.pending], [True, False])

    def test_contested_seat_and_cafe(self):
        for q in (M, F):
            other = q._replace(actor=23 - q.actor)
            listener = Binding(C, CHANGE[q.op], 0, 4)
            routes = ROUTES + (listener,)
            groups = (Group(1, B, (q,)), Group(2, A, (other,)))
            win, first = step(World(), groups[::-1], routes, VIEW)
            self.assertEqual((win, first), step(World(), groups, routes, VIEW))
            self.assertEqual((first, win.writes), ((), (1,)))
            self.assertEqual(relation(dict(win.cells), q), q.expected(True))
            done, calls = step(win, (), routes, VIEW)
            self.assertEqual([r.scope for r, _ in calls], [B, C, A])
            self.assertEqual(calls[1][0], listener)
            self.assertEqual(CHANGED.unpack(calls[1][1]), (*TAGS[listener.event][:2], 0, *handles(VIEW, C, q), q.index, 0))
            for (route, data), request, flags in ((calls[0], q, 0x300), (calls[2], other, 0)):
                self.assertEqual(route.event, RESULT[q.op])
                self.assertEqual(LIVE.unpack(data)[2:], (0, q.key, q.op | flags | (q.index << 16),
                                                        *handles(VIEW, route.scope, request)))
            self.assertFalse(step(done, (), routes, VIEW)[1])

    def test_denied_siblings_have_verdicts_without_group_writes(self):
        listener = Binding(C, CHANGE[F.op], 0, 4)
        groups = (Group(1, B, (M,)), Group(2, A, (F, M)))
        world, _ = step(World(), groups, ROUTES + (listener,), VIEW)
        self.assertEqual(world.writes, (1,))
        self.assertEqual(relation(dict(world.cells), F), (None,))
        self.assertEqual([(n.route.scope, n.claim.key, n.accepted) for n in world.pending],
                         [(B, 7, True), (A, 7, False), (A, 8, False)])

    def test_preflight_and_local_abort(self):
        for bad in (-1, True, 65536, 6):
            self.assertEqual(run(claims=(F, M._replace(key=bad))), World(2, 2))
        for bad in (M._replace(actor=11.0), F._replace(target=30.0),
                    M._replace(index=65536), M._replace(index=4), M._replace(actor=M.target),
                    F._replace(index=0), F._replace(op=True), F._replace(op=COMMAND_ID[RESERVE])):
            self.assertEqual(run(claims=(bad,)), World(2, 2))
        for routes in (ROUTES[1:], ROUTES + (ROUTES[0]._replace(declaration=99),)):
            self.assertEqual(run(routes=routes), World(2, 2))
        self.assertEqual(run(claims=(M, M)), World(2, 2))
        self.assertEqual(run(claims=(D,)), World(2, 2))
        aborted = Group(0, A, (M,), False)
        self.assertEqual(step(World(), (aborted,), ROUTES, VIEW)[0], World(2, 2))
        self.assertEqual(step(World(), (aborted, Group(1, A, (M,))), ROUTES, VIEW,
                              held=13, commands=31)[0], run())

    def test_subject_lost_at_serial_recheck(self):
        for subject in (M.actor, M.target):
            view = VIEW.copy()
            del view[A, subject]
            group = Group(1, A, (F, M))
            self.assertEqual(step(World(), (group,), ROUTES, view)[0], World(2, 2))
            denied = run(claims=group.claims, serial_view=view)
            self.assertEqual((denied.cells, denied.writes), ((), ()))
            self.assertEqual([r.accepted for r in denied.pending], [False, False])

    def test_shared_quotas_reserve_success_fanout_even_for_loser(self):
        self.assertEqual((COMMAND.size, DEFERRED.size, LIVE.size, CHANGED.size, PRIVATE.size), (24, 32, 32, 32, 128))
        routes = ROUTES + (Binding(C, "mount_change", 0, 5), Binding(B, "mount_change", 0, 6))
        for short in (dict(commands=31), dict(held=11), dict(backing=255)):
            self.assertEqual(run(claims=(F, M), routes=routes, **short), World(2, 2))
        full = run(claims=(F, M), routes=routes, held=10, commands=30, backing=256)
        self.assertEqual(len(full.pending), 4)
        groups = (Group(1, A, (M,)), Group(2, B, (M,)))
        for held, n in ((8, 4), (9, 3)):
            self.assertEqual(len(step(World(), groups, routes, VIEW, held=held)[0].pending), n)

    def test_busy_until_delivery_or_cancellation_commit(self):
        world = run()
        same_key = ROUTES + (Binding(A, "affordance_result", M.key, 42),)
        self.assertFalse(run(world, (F._replace(key=M.key),), same_key).pending)
        for routes in (ROUTES, (ROUTES[0]._replace(grant=2),) + ROUTES[1:]):
            blocked = run(world, (D,), routes)
            self.assertFalse(blocked.pending)
            self.assertEqual(blocked.writes, (1,))
            accepted, = run(blocked, (D,), routes).pending
            self.assertTrue(accepted.accepted)
            self.assertEqual(accepted.route, routes[0])

    def test_cancel_without_retargeting_and_refresh_handles(self):
        world = run()
        for change in (dict(grant=2), dict(scope=(7, 2)), dict(declaration=3)):
            self.assertFalse(step(world, (), (ROUTES[0]._replace(**change),), VIEW)[1])
        self.assertFalse(step(world, (), ROUTES[1:], VIEW)[1])
        for actor, target, flags in ((1001, 1002, 0x301), (0, 1002, 0x101), (1001, 0, 0x101)):
            view = {(A, 11): actor, (A, 20): target, (A, 21): 999}
            _, ((_, data),) = step(world, (), ROUTES, view)
            self.assertEqual(LIVE.unpack(data)[4:], ((M.index << 16) | flags, actor, target))

    def test_expiry_remount_and_recreated_absence(self):
        attached = run()
        detached = run(run(attached, ()), (D,))
        for world, q, inverse, repeat in (
                (attached, M, D, M), (run(claims=(F,)), F, F, F), (detached, D, M, D),
                (detached, D, M._replace(index=3), D._replace(index=3)),
                (detached, D, M._replace(actor=12), D._replace(actor=12))):
            initial = LIVE.unpack(step(world, (), ROUTES, VIEW)[1][0][1])
            self.assertEqual(initial[4], 0x300 | q.op | (q.index << 16))
            stale = native_transition(world, inverse, expire=q.op == RESERVE)
            recreated = native_transition(stale, repeat)
            self.assertEqual(dict(recreated.cells), dict(world.cells))
            for snapshot in (stale, recreated):
                n, = snapshot.pending
                self.assertTrue(n.invalidated)
                self.assertEqual(Notice.restore_result(n.pointer(), n.save_result(), n), n)
                _, ((_, data),) = step(snapshot, (), ROUTES, VIEW)
                self.assertEqual(LIVE.unpack(data)[4], 0x100 | q.op | (q.index << 16))
            self.assertFalse(world.pending[0].invalidated)
        unrelated = native_transition(detached, M._replace(index=3, actor=12))
        self.assertFalse(unrelated.pending[0].invalidated)

    def test_pause_restore_rollback_and_step_abort(self):
        opening = World(2**33, 20, 2**40)
        groups = (Group(1, A, (M,)), Group(2, B, (M,)))
        self.assertEqual(step(opening, groups, ROUTES, VIEW, abort=True), (opening, ()))
        staged, _ = step(opening, groups, ROUTES, VIEW)
        self.assertEqual(step(opening, groups, ROUTES, VIEW), (staged, ()))
        one, two = staged.pending
        self.assertEqual(DEFERRED.unpack(one.pointer()), (0x8015, 31, 41, 2**33, 20, 2**40))
        with self.assertRaises(ValueError):
            Notice.restore_result(two.pointer(), one.save_result(), one)
        for offset in (0, 2, 4, 8, 16, 24, 48, 64, 68, 72, 80, 88, 90, 92, 94, 96, 104, 112, 120):
            damaged = bytearray(one.save_result())
            damaged[offset] ^= 3 if offset == 88 else 1  # mount -> dismount is still a valid op
            with self.assertRaises(ValueError):
                Notice.restore_result(bytes(damaged[:32]), damaged, one)
        for _ in range(19):
            staged, calls = step(staged, (), ROUTES, VIEW, paused=True)
            self.assertEqual((staged.gameplay, calls), (21, ()))
        self.assertEqual(staged.control, opening.control + 20)
        pointers = tuple(n.pointer() for n in staged.pending)
        records = tuple(n.save_result() for n in staged.pending)
        for refs, rows in ((pointers[:1], records[:1]), (pointers, records[::-1]),
                           (pointers[:1] * 2, records[:1] * 2)):
            with self.assertRaises(ValueError):
                restore_results(staged.pending, refs, rows)
        loaded = staged._replace(pending=restore_results(staged.pending, pointers[::-1], records[::-1]))
        self.assertEqual(loaded, staged)
        self.assertEqual(step(loaded, (), ROUTES, VIEW, abort=True), (loaded, ()))
        done, calls = step(loaded, (), ROUTES, VIEW)
        self.assertEqual((done, calls), step(staged, (), ROUTES, VIEW))
        self.assertEqual([LIVE.unpack(data)[4] for _, data in calls], [0x20301, 0x20001])
        self.assertFalse(done.pending)


if __name__ == "__main__":
    unittest.main()
