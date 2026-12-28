"""Accepted collision at the last control of a D40 group. Offline oracle only.

Exact tuples stand for independently authenticated records. Tasks produce
ordered occurrence witnesses, not ecology or gameplay results. The fast
tariff, compatible implementation and off-step recovery space are hypotheses.
"""
from dataclasses import replace
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_locked as locked, test_m7_life_limits as limits
    from . import test_m7_owner_runs as owners
    from .test_m7_pressure import fixture
    from .test_m7_runtime import Row, State
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_locked as locked, test_m7_life_limits as limits
    import test_m7_owner_runs as owners
    from test_m7_pressure import fixture
    from test_m7_runtime import Row, State


# C=57, D=14. Controls 58..61 form the entire certified input group.
C = State(steps=39)
Q32 = 1 << 32  # flow_q16 × realm_q16 at 1× in both domains
ROWS = (Row(1, 0), Row(0, 20), Row(2), Row(3))
J = 61
DUE = 42
TARIFF = locked.Tariff((1,)*4, (1,)*4)
IMAGE = replace(fixture(), realm=7)
CONTENT = locked.canonical(IMAGE)
READER = locked.Direct(IMAGE, CONTENT)
LOAD = limits.Load(16, 49, 14)
# The build pins the immutable owner templates. A display name is insufficient
# to recognize a changed issuer, revision or compulsory barrier on resume.
OWNER_TEMPLATES = owners.LOCKED
PINNED = object()
_CONTRACT = J, DUE, LOAD, TARIFF, CONTENT, OWNER_TEMPLATES


def exact(actual, expected):
    """The fixture compares typed projections. 1.0, True and 1 cannot alias."""
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, tuple):
        return len(actual) == len(expected) and all(exact(a, b) for a, b in zip(actual, expected))
    return actual == expected


def current_contract():
    """A new appointment, service demand or build needs independent authority."""
    actual = J, DUE, LOAD, TARIFF, CONTENT, OWNER_TEMPLATES
    # These six pins contain only immutable value types and immutable tuples.
    return all(a is b or exact(a, b) for a, b in zip(actual, _CONTRACT))


def current_owners():
    """The complete registry must still resolve the approved immutable visits."""
    return ((owners.LOCKED is OWNER_TEMPLATES or exact(owners.LOCKED, OWNER_TEMPLATES))
            and type(owners.REGISTRY) is dict and len(owners.REGISTRY) == len(OWNER_TEMPLATES)
            and all(owners.REGISTRY.get(v.item) is v or exact(owners.REGISTRY.get(v.item), v)
                    for v in OWNER_TEMPLATES))


class Boundaries(NamedTuple):
    """The fixed incident qualifies only the uninterrupted 32-wide native passes."""
    widths: tuple = (32, 32)
    breaks: tuple = ((), ())
    pre_cuts: int = 0
    fold_cuts: int = 0


class Seal(NamedTuple):
    run: int = 7
    epoch: int = 2
    profile: tuple = ("MC", 48)
    peers: tuple = ((0, "ML"), (3, "DH"))
    generation: tuple = (IMAGE.root, IMAGE.world, IMAGE.realm, IMAGE.generation)
    # Local second, full-step deadline and exact closing remainder.
    appointment: tuple = ("market", 100, DUE, 13)
    rows: tuple = ROWS
    reset: tuple = (57, 8)
    activation: tuple = (J, 9)
    build: str = "fixture-1"
    boundaries: Boundaries = Boundaries()


class Switch(NamedTuple):
    approvals: tuple
    readers: tuple  # local leases in roster order, never in a shared proof


# External qualification fixtures, independent of the requesting incident.
# Exact records stand for prior approval of the implementation and resources
# by each target. There is deliberately no grant for a different build,
# profile, content generation, roster, price or per-step layout conversion.
DESKTOP = Seal(profile=("DA", 96), peers=((0, "DL"), (3, "DH")))
APPROVED = (
    ((0, Seal(), "ORD1/bloom-1", TARIFF), (3, Seal(), "ORD1/bloom-1", TARIFF)),
    ((0, DESKTOP, "ORD1/bloom-1", TARIFF), (3, DESKTOP, "ORD1/bloom-1", TARIFF)),
)


def matches_source(seal):
    # Offline comparison against the independently pinned logical words.
    # A newly validated local layout can still belong to a different world.
    try:
        identity = (IMAGE.root, IMAGE.world, IMAGE.realm, IMAGE.generation)
        return exact(identity, seal.generation) and locked.canonical(IMAGE) == CONTENT
    except (AttributeError, ValueError):
        return False


def qualified(seal, switch):
    if (type(seal) is not Seal or len(seal) != len(Seal._fields)
            or type(switch) is not Switch or len(switch) != len(Switch._fields)
            or type(switch.readers) is not tuple
            or type(APPROVED) is not tuple
            or not any(exact(switch.approvals, record) for record in APPROVED)
            or type(seal.peers) is not tuple or not 2 <= len(seal.peers) <= 4
            or any(type(peer) is not tuple or len(peer) != 2 for peer in seal.peers)
            or not matches_source(seal)
            or len(switch.readers) != len(seal.peers)
            or len({id(reader) for reader in switch.readers}) != len(seal.peers)
            or not exact(switch.approvals, tuple((slot, seal, "ORD1/bloom-1", TARIFF)
                                                 for slot, _ in seal.peers))):
        return False
    for reader in switch.readers:
        if type(reader) is not locked.Direct:
            return False
        try:
            reader.check(IMAGE)
        except ValueError:
            return False
    return True


class Cut(NamedTuple):
    clock: State
    calendar: tuple
    witnesses: tuple
    reset: tuple
    effects: tuple
    grant: bool
    consumed: int
    exit_due: bool = False


# Independent comparison records for C+1 through J-1. The pause at 59
# produces a receipt but consumes neither a calendar nor a gameplay step.
HISTORY = (((7, 2, 58, 0), b"\x01"), ((7, 2, 59, 0), b"\x01"), ((7, 2, 60, 0), b"\x03"))
TRACE = (
    Cut(State(0, 0, 40, 1), (99, 58*Q32+13), (), (57, 8), HISTORY[:1], False, 16),
    Cut(State(20, 0, 40, 1), (99, 58*Q32+13), (), (57, 8), HISTORY[:2], False, 16),
    Cut(State(20, 0, 41, 3), (99, 59*Q32+13), (), (57, 8), HISTORY, True, 17),
)


def advance(cut, seal, tick, row):
    clock = cut.clock.apply(row)
    seconds, remainder = cut.calendar
    whole, remainder = divmod(remainder + (clock.steps-cut.clock.steps)*Q32, 60*Q32)
    effect = ((seal.run, seal.epoch, tick, 0), bytes((clock.position,)))
    return cut._replace(clock=clock, calendar=(seconds+whole, remainder),
                        effects=cut.effects + (effect,))


def replay(seal):
    """Quarantined C through J-1. One effect per historical control."""
    cut = Cut(C, (99, 57*Q32+13), (), seal.reset, (), False, 16)
    trace = []
    for tick, row in enumerate(seal.rows[:-1], 58):
        cut = advance(cut, seal, tick, row)
        if tick == 60:  # historical entry consumed sequence 17
            cut = cut._replace(grant=True, consumed=17)
        trace.append(cut)
    return tuple(trace)


def scalar_order():
    """Independent §9.5 comparison order for identities only, without the planner."""
    groups = (("P0", 1), ("freeze", 1), ("BS1a", 4), ("four leads", 1),
              ("prepare", 10), ("BS1b", 4), ("fold", 10))
    tail = ("corridor", "territory", "publish", "yield", "fish", "host", "guest",
            "Maren", "Kit", "Maren quest", "Kit quest", "seal", "kettle", "overlook",
            "lease", "repair", "seam", "footing", "recognition", "Ada", "Ben",
            "freight", "bakery", "care", "rebook", "interrupt", "crew", "site")
    return (tuple((owner, i) for owner, count in groups for i in range(count)) +
            tuple((owner, 0) for owner in tail))


def plan(tariff, reader, boundaries=Boundaries()):
    """Group comparison identities into paid chunks. This journal cannot schedule service."""
    if not exact(boundaries, Boundaries()):
        raise ValueError("unapproved dispatch boundaries")
    # A retained witness carries only the name. Verify the lookup used to
    # resolve that name as well as the ordered list used to price it.
    if not current_owners():
        raise ValueError("changed owner templates")
    work, prep, fold = locked.collision(
        IMAGE, reader, tariff, pre_cuts=boundaries.pre_cuts, fold_cuts=boundaries.fold_cuts,
        widths=boundaries.widths, breaks=boundaries.breaks, extra=0, guard=int(tariff is not None))
    # A task is one charged chunk. Preserve row order inside both passes.
    def singles(name, n):
        return tuple(((name, i),) for i in range(n))

    def packets(name, blocks):
        return tuple(tuple((name, i) for i in range(b.start, b.stop)) for b in blocks)

    # The numeric probe ledger gives counts, not dispatch order. In particular
    # the inquiry precedes preparation and freight follows publication.
    visits = tuple(((v.item, 0),) for v in owners.LOCKED)
    tasks = (singles("P0", 1) + singles("freeze", 1) + singles("lookup", work.lookups) +
             singles("BS1a", 4) + visits[:1] + singles("guard", work.guard) +
             packets("prepare", prep) + singles("BS1b", 4) + packets("fold", fold) +
             visits[1:3] + singles("publish", 1) + singles("yield", 1) + singles("fish", 1) +
             visits[3:])
    if len(tasks) != work.total:
        raise ValueError("fixture requires one-unit chunks")
    if not exact(occurrences(tasks), scalar_order()):
        raise ValueError("changed dispatch order")
    return tasks


def occurrences(tasks):
    return tuple(x for chunk in tasks for x in chunk if x[0] not in ("guard", "lookup"))


class Incident:
    """Single writer. Keep the paid journal outside the reversible world."""

    def __init__(self, seal=Seal(), *, paid=0, retained=0, reader=READER, tariff=TARIFF,
                 service=limits.FUNDED):
        if (type(seal) is not Seal or len(seal) != len(Seal._fields)
                or type(seal.peers) is not tuple
                or not 2 <= len(seal.peers) <= 4
                or any(type(peer) is not tuple or len(peer) != 2
                       or type(peer[0]) is not int or not 0 <= peer[0] < 4
                       or type(peer[1]) is not str for peer in seal.peers)):
            raise ValueError("invalid co-op roster")
        self.slots = tuple(slot for slot, _ in seal.peers)
        if self.slots != tuple(sorted(set(self.slots))):
            raise ValueError("need unique slots in canonical order")
        self.seal = seal
        self._service = service  # competing obligations at this same physical cut
        self.reader = reader
        self.tariff = tariff
        self.switch = None
        self.tasks = self._plan(tariff, reader, seal.boundaries)
        self._original = self.implementation(), self.reader
        self._epoch = IMAGE.epoch if reader is not None else None
        self.opening = TRACE[-1]
        # One destination per slot. Preserve different acknowledged prefixes.
        self.delivered = tuple(HISTORY[:n] for n in (2, 1, 0, 3)[:len(self.slots)])
        self.peers = tuple((slot, seal, TRACE) for slot in self.slots)
        # Independently agreed scalar witnesses. They are comparison material
        # only. Never install them in place of completing the original step.
        effects = HISTORY + (((7, 2, 61, 0), b"\x06"),)
        pre = Cut(State(steps=42, position=6), (100, 13), scalar_order(), (57, 8), effects, True, 17)
        post = pre._replace(reset=(61, 9), grant=False, exit_due=True)
        self.roots = tuple((slot, seal, pre, post) for slot in self.slots)
        # Failed or invalidated earlier work remains charged without any credit.
        self.spent = locked.integer(paid)
        # Import an already paid prefix from before the incident, if any.
        retained = locked.integer(retained, 0, min(self.spent, len(self.tasks)))
        self.private = tuple(self.receipt(i) for i in range(retained))
        self.installed = None
        self._pin = self._progress()

    def _progress(self):
        # The single writer keeps this independent local pin across retries.
        # Only the paid journal projection can be supplied through saved.
        return (self.seal, self.slots, self._service, self.switch, self.spent, self.private,
                self.installed, self.delivered, self._original, self._epoch, self.reader, self.tariff,
                self.tasks, self.opening, self.peers, self.roots)

    def discard_suffix(self, lost):
        """Invalidate dependent private results without refunding their charges."""
        if self.installed is not None or not exact(self._progress(), self._pin):
            raise ValueError("invalid journal")
        self.private = self.private[:-locked.integer(lost, 1, len(self.private))]
        self._pin = self._progress()

    def implementation(self):
        layouts = {type(None): "unlinked", locked.Direct: "ORD1", locked.pressure.Atlas: "directory"}
        return self.tariff, layouts.get(type(self.reader))

    def receipt(self, i):
        # A local paid prefix cannot cross activation epochs. The local
        # reader object itself belongs only in the writer's pin, never here.
        return self.seal, (*self.implementation(), self._epoch, self._service), i, self.tasks[i]

    def _plan(self, tariff, reader, boundaries):
        return plan(tariff, reader, boundaries)

    def _switch_prefix(self, tasks):
        # Original approvals carry no evidence of portable operations.
        return 0

    def _eligible(self, evidence):
        return evidence is None

    def _dispatch(self, i):
        # Only dispatch produces a new result. Checking a receipt is read-only.
        return self.receipt(i)

    def resume(self, *, proofs=PINNED, saved=PINNED, cursors=PINNED, spool=4,
               service=PINNED, stop=None, abort=False, roots=PINNED, switch=None,
               boundaries=PINNED, evidence=None):
        if (not current_contract() or self.installed is not None or not exact(self._progress(), self._pin)
                or not self._eligible(evidence)
                or type(abort) is not bool
                or (abort and stop is None) or (stop is not None and type(stop) is not int)):
            return False
        seal = self.seal
        # Compare against independent pins, never a caller's closing image.
        proofs = self.peers if proofs is PINNED else proofs
        cursors = self.delivered if cursors is PINNED else cursors
        saved = (self.spent, self.private) if saved is PINNED else saved
        roots = self.roots if roots is PINNED else roots
        service = self._service if service is PINNED else service
        boundaries = seal.boundaries if boundaries is PINNED else boundaries
        if (not exact(seal, Seal(profile=seal.profile, peers=seal.peers))
                or not exact(boundaries, seal.boundaries)
                or not exact(proofs, self.peers) or not exact(saved, (self.spent, self.private))
                or not exact(proofs, tuple((slot, seal, TRACE) for slot in self.slots))
                or not exact(cursors, self.delivered) or len(cursors) != len(self.slots)
                or type(spool) is not int or spool < len(HISTORY)+1
                or not exact(replay(seal), TRACE) or not exact(self.opening, TRACE[-1])
                or any(not exact(old, HISTORY[:len(old)]) for old in cursors)
                or type(self.tasks) is not tuple or len(self.private) > min(self.spent, len(self.tasks))
                or any(not exact(r, self.receipt(i)) for i, r in enumerate(self.private))):
            return False

        try:
            source = locked.pin(IMAGE)
            if self.switch is None:
                if (not exact((self.implementation(), self.reader), self._original)
                        or not matches_source(seal)
                        or (self.tariff is not None and not exact(self.tariff, TARIFF))):
                    return False
            elif (not qualified(seal, self.switch)
                  or self.reader is not self.switch.readers[0]
                  or not exact(self.implementation(), (TARIFF, "ORD1"))):
                return False
            if (not exact(self._plan(self.tariff, self.reader, boundaries), self.tasks)
                    or (self.reader is not None and not exact(self._epoch, IMAGE.epoch))):
                return False
            tasks, start = self.tasks, len(self.private)
            if switch is not None:
                if (self.tariff is not None or self.reader is not None
                        or not qualified(seal, switch)):
                    return False
                tasks = self._plan(TARIFF, switch.readers[0], boundaries)
                start = locked.integer(self._switch_prefix(tasks), 0, min(len(self.private), len(tasks)))
                if not exact(self.tasks[:start], tasks[:start]):
                    return False
        except ValueError:  # absent or invalidated lease
            return False
        closing = advance(self.opening, seal, J, seal.rows[-1])
        second, remainder = closing.calendar
        if not exact(("market", second, closing.clock.steps, remainder), seal.appointment):
            return False
        peers = tuple(tier for _, tier in seal.peers)
        if (type(seal.profile) is not tuple or not exact(service, self._service)
                or type(service) is not limits.Cut or len(service) != len(limits.Cut._fields)
                or type(service.other) is not limits.Load or len(service.other) != len(limits.Load._fields)
                or not limits.fits(peers, DUE, LOAD, service, frozen=seal.profile)):
            return False
        cap = {"MC": 48, "DA": 56}[seal.profile[0]]
        if (self.spent + len(tasks) - start > cap or
                (stop is not None and not start <= stop < len(tasks))):
            return False

        if switch is not None:
            # No new incident, recharge or retrospective credit. Invalidate
            # old results only after the entire replacement passes preflight.
            self.switch, self.tariff, self.reader = switch, TARIFF, switch.readers[0]
            self._epoch = IMAGE.epoch
            self.tasks, self.private = tasks, self.private[:start]
        # The only fields a dispatch can advance are the paid debit and
        # the complete result prefix. Never bless edits made by a callback.
        issued = self._progress()
        debit, complete = self.spent, self.private

        def dispatch_current():
            # All fields of this projection are immutable or local reader
            # handles. Recheck the latter against the source lease separately.
            live = self._progress()
            expected = issued[:4] + (debit, complete) + issued[6:]
            return (len(live) == len(expected)
                    and all(a is b or exact(a, b) for a, b in zip(live, expected)))

        def save_progress():
            self.spent, self.private = debit, complete
            self._pin = issued[:4] + (debit, complete) + issued[6:]

        for i in range(start, len(self.tasks)):
            if i == stop:  # suspend before dispatch or abort after debit
                debit += int(abort)
                self.spent = debit
                save_progress()
                return False
            debit += 1
            self.spent = debit
            try:
                expected = self.receipt(i)
                result = self._dispatch(i)
                locked.pressure._check_pin(IMAGE, source)
                if (not dispatch_current() or not exact(result, expected)
                        or not current_contract() or not current_owners()):
                    raise ValueError("changed dispatch")
            except ValueError:
                # A failed kernel still cost its dispatch. Keep only the
                # preceding complete results and permit a funded retry.
                save_progress()
                return False
            complete += (result,)
            self.private = complete

        save_progress()  # disagreement at J leaves all dispatches charged
        try:
            if (not exact(self._progress(), self._pin) or not current_contract()
                    or not self._eligible(evidence)
                    or not exact(self._plan(self.tariff, self.reader, boundaries), tasks)
                    or not exact(complete, tuple(self.receipt(i) for i in range(len(tasks))))
                    or not exact(tuple(r[-1] for r in complete), tasks)
                    or (self.switch is not None and not qualified(seal, self.switch))):
                return False
            locked.pressure._check_pin(IMAGE, source)
            if not dispatch_current():
                return False
        except ValueError:
            return False
        witnesses = occurrences(chunk for _, _, _, chunk in self.private)
        # Agreed J, then the logged PermissionReset. Expire the historical
        # grant, latch the occupied exit and retain consumed sequences.
        pre = closing._replace(witnesses=witnesses)
        post = pre._replace(reset=seal.activation, grant=False, exit_due=True)
        if (not exact(roots, self.roots)
                or not exact(roots, tuple((slot, seal, pre, post) for slot in self.slots))):
            return False
        self.installed = post
        self._pin = self._progress()
        return True

    def drain(self, acknowledgments=PINNED):
        """Default to synchronous delivery. A blocked reader ACKs only its prefix."""
        if not exact(self._progress(), self._pin):
            raise ValueError("invalid delivery journal")
        if self.installed is None:
            return ()
        effects = self.installed.effects
        owed = tuple(effects[len(old):] for old in self.delivered)
        if acknowledgments is PINNED:
            acknowledgments = tuple(zip(self.slots, owed))
        if (type(acknowledgments) is not tuple or len(acknowledgments) != len(self.slots)
                or any(type(a) is not tuple or len(a) != 2 or type(a[1]) is not tuple
                       or not exact(a, (slot, pending[:len(a[1])]))
                       for a, slot, pending in zip(acknowledgments, self.slots, owed))):
            raise ValueError("invalid receipt acknowledgment")
        accepted = tuple(prefix for _, prefix in acknowledgments)
        self.delivered = tuple(old + new for old, new in zip(self.delivered, accepted))
        self._pin = self._progress()
        return accepted


class LockedRecovery(unittest.TestCase):
    def test_callback_cannot_replace_the_guard_even_for_one_dispatch(self):
        for fault in ("truncate", "replace", "debit"):
            hold = Incident()
            issue, tasks = hold._dispatch, hold.tasks
            guard = tasks.index((("guard", 0),))

            def change(i):
                result = issue(i)
                if i == guard-1:
                    if fault == "debit":
                        hold.spent = 0
                        raise ValueError("failed job")
                    held = tasks[:guard]+((("lookup", 18),),)+tasks[guard+1:]
                    hold.tasks = () if fault == "truncate" else held
                if i == guard:
                    hold.tasks = tasks
                return result

            with patch.object(hold, "_dispatch", change):
                self.assertFalse(hold.resume())
            self.assertEqual((hold.spent, len(hold.private), hold.installed), (guard, guard-1, None))
            hold.tasks = tasks
            self.assertTrue(hold.resume())
            self.assertEqual((hold.spent, hold.private[guard][-1]), (47, (("guard", 0),)))

    def test_last_dispatch_cannot_reseal_a_remap_or_wrong_receipt(self):
        for fault in ("source", "receipt", "cursor", "visit"):
            image = replace(IMAGE)
            with patch.object(sys.modules[__name__], "IMAGE", image), patch.dict(owners.REGISTRY):
                hold = Incident(reader=locked.Direct(image, CONTENT))
                issue = hold._dispatch

                def changed(i):
                    result = issue(i)
                    if i == len(hold.tasks)-1:
                        if fault == "source":
                            image.__init__(**vars(replace(image, generation=33)))
                        elif fault == "receipt":
                            return (*result[:2], float(i), result[-1])
                        elif fault == "cursor":
                            hold.delivered = ((), ())
                        else:
                            owners.REGISTRY["site"] = owners.REGISTRY["crew"]
                    return result

                with patch.object(hold, "_dispatch", changed):
                    self.assertFalse(hold.resume())
                self.assertEqual((hold.spent, hold.installed), (46, None))
                if fault == "cursor":
                    self.assertRaises(ValueError, hold.drain)
                else:
                    self.assertEqual(hold.drain(), ())
                if fault in ("source", "receipt", "visit"):
                    self.assertEqual(len(hold.private), 45)

    def test_ordered_prefix_matches_each_physical_boundary(self):
        for tariff, reader in ((None, None), (TARIFF, None), (None, READER), (TARIFF, READER)):
            tasks = plan(tariff, reader)
            seen = []
            paid = []
            for task in tasks:
                paid.append(task[0][0])
                seen.extend(occurrences((task,)))
                self.assertEqual(tuple(seen), scalar_order()[:len(seen)])
            self.assertEqual(tuple(seen), scalar_order())
            self.assertEqual(paid[:2], ["P0", "freeze"])
            if reader is None:
                self.assertEqual(paid[2:22], ["lookup"] * 20)
            self.assertLess(paid.index("four leads"), paid.index("prepare"))
            self.assertLess(paid.index("territory"), paid.index("publish"))
            self.assertLess(paid.index("Ben"), paid.index("freight"))
        # Same totals and probe IDs, wrong physical interleaving.
        hold = Incident()
        self.assertFalse(hold.resume(stop=19))
        before = hold._progress()
        visits = owners.LOCKED
        last = visits[-1]
        for changed in (visits[:-2] + visits[-2:][::-1],
                        visits[:-1] + (last._replace(route=last.route._replace(barrier=1)),),
                        visits[:-1] + (last._replace(route=last.route._replace(revision=2)),)):
            with patch.object(owners, "LOCKED", changed):
                self.assertFalse(hold.resume())
                self.assertEqual(hold._progress(), before)
        self.assertTrue(hold.resume())

    def test_retained_name_must_still_resolve_to_its_original_owner(self):
        hold = Incident()
        stop = hold.tasks.index((("care", 0),))
        self.assertFalse(hold.resume(stop=stop))
        before = hold._progress()
        for name in ("Ben", "care"):
            visit = owners.REGISTRY[name]
            for replacement in (None, owners.REGISTRY["Ada"],
                                visit._replace(route=visit.route._replace(branch=2)),
                                visit._replace(route=visit.route._replace(revision=True))):
                with patch.dict(owners.REGISTRY, {name: replacement}):
                    self.assertFalse(hold.resume())
                    self.assertEqual(hold._progress(), before)
        self.assertTrue(hold.resume())
        self.assertEqual(hold.spent, 46)

    def test_boundary_changes_block_switch_and_paid_retries_even_at_same_price(self):
        approved = Switch(APPROVED[0], (READER, locked.Direct(IMAGE, CONTENT)))
        hold = Incident(tariff=None, reader=None, paid=2, retained=2)
        approved_shape = hold.seal.boundaries
        stale = (approved_shape._replace(widths=(33, 32)),
                 approved_shape._replace(breaks=((32,), ())),
                 approved_shape._replace(pre_cuts=1 << 3),
                 approved_shape._replace(fold_cuts=1 << 7))
        for shape in stale:
            work, _, _ = locked.collision(
                IMAGE, READER, TARIFF, pre_cuts=shape.pre_cuts, fold_cuts=shape.fold_cuts,
                widths=shape.widths, breaks=shape.breaks, extra=0, guard=1)
            self.assertEqual(work.total, 46)
        invalid = stale + (None, tuple(approved_shape), tuple.__new__(Boundaries, ()),
                           approved_shape._replace(pre_cuts=False),
                           approved_shape._replace(breaks=((1, 2), (1,))))
        for change in (approved, None):
            before = hold._progress()
            for shape in invalid:
                self.assertFalse(hold.resume(switch=change, boundaries=shape))
                self.assertEqual(hold._progress(), before)
            if change:
                self.assertFalse(hold.resume(switch=change, stop=19))
                self.assertEqual((hold.spent, len(hold.private)), (21, 19))
        self.assertTrue(hold.resume(boundaries=approved_shape))
        self.assertEqual(hold.spent, 48)

    def test_paid_prefix_binds_original_activation_and_service_cut(self):
        hold = Incident()
        self.assertFalse(hold.resume(stop=8))
        saved = hold.spent, hold.private
        with patch.object(hold, "reader", locked.Direct(IMAGE, CONTENT)):
            self.assertFalse(hold.resume(saved=saved))
        newer = replace(IMAGE, epoch=IMAGE.epoch + 1)
        with patch.object(sys.modules[__name__], "IMAGE", newer):
            fresh = locked.Direct(newer, CONTENT)
            with patch.object(hold, "reader", fresh):
                self.assertFalse(hold.resume())
            rebound = Incident(reader=fresh, paid=8, retained=8)
            self.assertFalse(rebound.resume(saved=saved))
            self.assertTrue(rebound.resume())  # independently paid in the current epoch
        noisy = limits.FUNDED._replace(other=limits.Load(1, 0, 0))
        concurrent = Incident(service=noisy, paid=8, retained=8)
        self.assertFalse(concurrent.resume(saved=saved))
        self.assertTrue(concurrent.resume())
        self.assertEqual((hold.spent, hold.private), saved)
        self.assertTrue(hold.resume(saved=saved))
        # An unsupported price table still sums to a plausible MC admission.
        alternate = locked.Tariff((1, None, None, 1), (1, None, None, 1))
        hold = Incident(tariff=alternate)
        self.assertEqual(len(hold.tasks), 48)
        self.assertFalse(hold.resume())
        self.assertEqual((hold.spent, hold.private), (0, ()))

    def test_no_new_credits_from_waits_or_reloads(self):
        for profile, peers, cap in ((("MC", 48), ((0, "ML"), (3, "DH")), 48),
                                    (("MC", 48), ((0, "DL"), (3, "DH")), 48),
                                    (("DA", 96), ((0, "DL"), (3, "DH")), 56)):
            seal = Seal(profile=profile, peers=peers)
            for tariff, reader, demand in ((None, None, 79), (None, READER, 59),
                                           (TARIFF, None, 66)):
                hold = Incident(seal, tariff=tariff, reader=reader)
                self.assertEqual(len(hold.tasks), demand)
                for _ in range(3):
                    self.assertFalse(hold.resume())
                    self.assertEqual((hold.spent, hold.private, hold.drain()), (0, (), ()))
            self.assertTrue(Incident(seal, paid=cap-46).resume())
            self.assertFalse(Incident(seal, paid=cap-45).resume())

    def test_competing_service_remains_due_across_retries(self):
        mh = Seal(profile=("MC", 64), peers=((0, "MH"), (3, "DH")))
        full = limits.FUNDED._replace(other=limits.Load(48, 15, 0))
        hold = Incident(mh, service=full)
        self.assertFalse(hold.resume(stop=8))
        self.assertFalse(hold.resume(service=limits.FUNDED))
        self.assertEqual(hold.spent, 8)
        self.assertTrue(hold.resume(service=full))
        for busy in (limits.FUNDED._replace(other=limits.Load(51, 0, 0)),
                     full._replace(last_use=(42,)), full._replace(held=1),
                     tuple.__new__(limits.Cut, ()), full._replace(other=tuple.__new__(limits.Load, ()))):
            hold = Incident(mh, service=busy)
            self.assertFalse(hold.resume(service=busy))
            self.assertFalse(hold.resume())
            self.assertFalse(hold.resume(service=limits.FUNDED))
            self.assertEqual((hold.spent, hold.private, hold.installed), (0, (), None))

    def test_approved_replacement_keeps_the_same_blocked_incident(self):
        other = locked.Direct(IMAGE, locked.canonical(IMAGE))
        stale = replace(IMAGE, epoch=IMAGE.epoch+1)
        expired = locked.Direct(stale, locked.canonical(stale))
        for seal, cap, approval in ((Seal(), 48, APPROVED[0]), (DESKTOP, 56, APPROVED[1])):
            paid = cap - 46
            # A locally substituted quote cannot attest to its own approval.
            unapproved = Incident(seal, tariff=None, reader=None)
            unapproved.tariff, unapproved.reader = TARIFF, READER
            unapproved.tasks = plan(TARIFF, READER)
            self.assertFalse(unapproved.resume())
            hold = Incident(seal, tariff=None, reader=None, paid=paid, retained=2)
            original = hold.spent, hold.private
            before = hold.seal, hold.peers, hold.roots, hold.opening, hold.delivered
            self.assertEqual(len(hold.tasks), 79)
            self.assertFalse(hold.resume())
            change = Switch(approval, (READER, other))
            unapproved.switch = change  # bypass the actual switch and its preflight
            self.assertFalse(unapproved.resume())
            self.assertFalse(hold.resume(switch=tuple.__new__(Switch, ())))
            slot, _, kernel, tariff = approval[1]
            wrong_profile = APPROVED[1] if seal.profile[0] == "MC" else APPROVED[0]
            for records in ((), approval[:1], approval[::-1], wrong_profile,
                            (approval[0], (slot, seal._replace(build="other"), kernel, tariff)),
                            (approval[0], (slot, seal, kernel, None))):
                self.assertFalse(hold.resume(switch=change._replace(approvals=records)))
            for cold in ((None, other), (READER, None), (READER, expired), (READER,),
                         (READER, READER), (READER, object.__new__(locked.Direct))):
                self.assertFalse(hold.resume(switch=change._replace(readers=cold)))
            self.assertFalse(hold.resume(switch=change, spool=3))
            self.assertFalse(hold.resume(switch=change, service=limits.FUNDED._replace(held=1)))
            self.assertEqual((hold.spent, hold.private), original)
            self.assertEqual(len(hold.tasks), 79)

            # At the switch even matching early chunks lose their credit.
            self.assertFalse(hold.resume(switch=change, stop=0))
            self.assertEqual((hold.spent, hold.private, len(hold.tasks)), (paid, (), 46))
            self.assertEqual((hold.seal, hold.peers, hold.roots, hold.opening, hold.delivered), before)
            self.assertFalse(hold.resume(saved=original))
            self.assertFalse(hold.resume(switch=change))
            self.assertFalse(hold.resume(stop=2))
            self.assertEqual(hold.private[0][-1], original[1][0][-1])
            self.assertFalse(hold.resume(saved=(hold.spent, original[1])))
            self.assertEqual(hold.drain(), ())
            self.assertTrue(hold.resume())
            self.assertEqual((hold.spent, hold.installed), (cap, before[2][0][-1]))
            for old, owed in zip(before[-1], hold.drain()):
                self.assertEqual(old + owed, hold.installed.effects)
            self.assertEqual(hold.drain(), ((), ()))

            # Even a verified reader cannot rescue 3 spent on MC or 11 on DA.
            over = Incident(seal, tariff=None, reader=None, paid=paid+1, retained=2)
            self.assertFalse(over.resume(switch=change))
            self.assertEqual((over.spent, len(over.tasks), over.private), (paid+1, 79, original[1]))
            self.assertIsNone(over.installed)

    def test_fresh_leases_still_require_the_approved_world_and_content(self):
        hold = Incident(tariff=None, reader=None, paid=2, retained=2)
        old = hold.private
        relocated = replace(fixture(1), realm=7)
        for image in (replace(IMAGE, world=1234), replace(IMAGE, realm=6543),
                      replace(IMAGE, generation=27), replace(IMAGE, root=b"r"*32),
                      replace(IMAGE, data=b"\x01"+IMAGE.data[1:]), relocated):
            with patch.object(sys.modules[__name__], "IMAGE", image):
                payload = locked.canonical(image)
                change = Switch(APPROVED[0], tuple(locked.Direct(image, payload) for _ in range(2)))
                if image is relocated:
                    # Same logical terms under a different physical ordering.
                    self.assertTrue(hold.resume(switch=change))
                    self.assertEqual(hold.spent, 48)
                else:
                    self.assertFalse(qualified(hold.seal, change))
                    self.assertFalse(hold.resume(switch=change))
                    self.assertEqual((hold.spent, hold.private, hold.switch), (2, old, None))

    def test_selected_peer_leases_and_approval_survive_suspension(self):
        other = locked.Direct(IMAGE, CONTENT)
        change = Switch(APPROVED[0], (READER, other))
        hold = Incident(tariff=None, reader=None, paid=2, retained=2)
        self.assertFalse(hold.resume(switch=change, stop=4))
        self.assertEqual((hold.spent, len(hold.private)), (6, 4))
        for invalid in (None, change._replace(approvals=APPROVED[1]),
                        change._replace(readers=(other, READER)),
                        change._replace(readers=(READER, locked.Direct(IMAGE, CONTENT)))):
            with patch.object(hold, "switch", invalid):
                self.assertFalse(hold.resume())
        with patch.object(hold, "reader", other):
            self.assertFalse(hold.resume())
        with patch.object(sys.modules[__name__], "APPROVED", APPROVED[1:]):
            self.assertFalse(hold.resume())  # peer approval withdrawn after selection
        self.assertEqual((hold.spent, len(hold.private)), (6, 4))
        self.assertTrue(hold.resume())
        self.assertEqual(hold.spent, 48)

    def test_progress_cannot_be_rewound_or_invented(self):
        hold = Incident(paid=3)
        self.assertFalse(hold.resume())
        with patch.object(hold, "spent", 0):
            self.assertFalse(hold.resume(saved=(0, ())))
        with patch.object(hold, "private", (hold.receipt(0),)):
            self.assertFalse(hold.resume())
        self.assertEqual((hold.spent, hold.private), (3, ()))

        hold = Incident()
        self.assertFalse(hold.resume(stop=5))
        original = hold.private
        hold.discard_suffix(2)
        with patch.object(hold, "private", original):
            self.assertFalse(hold.resume())
        with patch.object(hold, "delivered", ((), ())):
            self.assertFalse(hold.resume())
        self.assertTrue(hold.resume())
        self.assertEqual(hold.spent, 48)
        old = hold.delivered
        hold.drain()
        with patch.object(hold, "delivered", old):
            with self.assertRaises(ValueError):
                hold.drain()
        with patch.object(hold, "installed", None):
            self.assertFalse(hold.resume())
        self.assertEqual(hold.drain(), ((), ()))

    def test_each_pause_and_abort_matches_uninterrupted_scalar_order(self):
        baseline = Incident()
        self.assertTrue(baseline.resume())
        self.assertEqual(baseline.spent, 46)
        result = baseline.installed
        self.assertEqual((result.clock, result.reset, result.grant, result.consumed),
                         (State(steps=42, position=6), (61, 9), False, 17))
        self.assertEqual(result.calendar, (100, 13))
        self.assertTrue(result.exit_due)
        self.assertEqual(result.witnesses, scalar_order())
        self.assertEqual(len(set(result.witnesses)), 59)
        self.assertLess(result.witnesses.index(("fold", 9)), result.witnesses.index(("corridor", 0)))
        pre = result._replace(reset=(57, 8), grant=True, exit_due=False)
        roots = ((0, Seal(), pre, result), (3, Seal(), pre, result))
        for cut in range(46):
            attempt = Incident(paid=1)
            self.assertFalse(attempt.resume(stop=cut))
            self.assertEqual(attempt.opening.clock, State(steps=41, position=3))
            self.assertFalse(attempt.resume(stop=cut, abort=True))
            self.assertEqual((attempt.spent, len(attempt.private)), (cut+2, cut))
            for bad in (roots[:1], (roots[0], (3, Seal(), result, result)),
                        (roots[0], (3, Seal(), pre, result._replace(consumed=0)))):
                self.assertFalse(attempt.resume(roots=bad))
            self.assertEqual(attempt.drain(), ())
            self.assertIsNone(attempt.installed)
            before = attempt.delivered
            self.assertTrue(attempt.resume(roots=roots))
            self.assertEqual((attempt.spent, attempt.installed), (48, baseline.installed))
            self.assertFalse(attempt.resume())
            for old, pending in zip(before, attempt.drain()):
                self.assertEqual(old + pending, result.effects)
            self.assertEqual(attempt.drain(), ((), ()))

    def test_receipt_identity_peer_agreement_and_storage(self):
        hold = Incident()
        self.assertFalse(hold.resume(stop=11))
        paid = hold.spent, hold.private
        first, second = hold.peers
        seal = hold.seal
        for edit in (dict(run=8), dict(epoch=3), dict(profile=("DA", 96)),
                     dict(generation=(b"new", 1, 7, 3)), dict(appointment=("market", 100, 43, 13)),
                     dict(appointment=("market", 100, 42, 14)), dict(run=7.0),
                     dict(rows=ROWS[:-1]+(Row(9),)), dict(reset=(57, 7)),
                     dict(activation=(65, 9)), dict(build="other")):
            self.assertFalse(hold.resume(proofs=(first, (3, seal._replace(**edit), TRACE))))
        for proofs in (None, (first,), (second, second), (first, (3, seal, C))):
            self.assertFalse(hold.resume(proofs=proofs))
        shifted = replace(fixture(1), realm=7)
        for reader in (None, locked.Direct(shifted, locked.canonical(shifted))):
            hold.reader = reader
            self.assertFalse(hold.resume())
        hold.reader = READER
        for saved in ((0, ()), (11, paid[1][::-1]), (10, paid[1]), (11, paid[1][:-1])):
            self.assertFalse(hold.resume(saved=saved))
        a, b = hold.delivered
        key, payload = b[0]
        for cursors in ((a,), (a, ()), (a, ((key, b"edited"),)), (a, ((a[1][0], payload),))):
            self.assertFalse(hold.resume(cursors=cursors))
        self.assertFalse(hold.resume(spool=3))
        for service in (limits.FUNDED._replace(held=1), limits.FUNDED._replace(last_use=(42,)*16),
                        limits.FUNDED._replace(other=limits.Load(33, 0, 0))):
            self.assertFalse(hold.resume(service=service))
        self.assertEqual((hold.spent, hold.private), paid)
        self.assertTrue(hold.resume(saved=paid))

    def test_immutable_journal_and_typed_proofs(self):
        attempt = Incident(paid=2)
        for invalid in (-2, 0, 1.0, None):
            self.assertFalse(attempt.resume(stop=0, abort=invalid))
        for stop in (None, -1, False, 0.0, 46):
            self.assertFalse(attempt.resume(stop=stop, abort=True))
        self.assertEqual((attempt.spent, attempt.private), (2, ()))
        self.assertTrue(attempt.resume())
        self.assertEqual(attempt.spent, 48)

        hold = Incident()
        self.assertFalse(hold.resume(stop=1))
        self.assertFalse(hold.resume(saved=(True, hold.private)))
        edited = TRACE[0], TRACE[1]._replace(calendar=(99, 59*Q32+13)), TRACE[2]
        self.assertFalse(hold.resume(proofs=((0, Seal(), edited), hold.peers[1])))
        self.assertEqual(hold.spent, 1)
        first, (_, seal, pre, post) = hold.roots
        for edit in (dict(consumed=17.0), dict(grant=0), dict(exit_due=False),
                     dict(calendar=(100, 14)), dict(reset=(61, 10))):
            self.assertFalse(hold.resume(roots=(first, (3, seal, pre, post._replace(**edit)))))
        self.assertFalse(hold.resume(roots=Incident(DESKTOP).roots))
        self.assertEqual(hold.drain(), ())
        self.assertTrue(hold.resume())

    def test_distinct_destinations_acknowledge_only_contiguous_receipts(self):
        for invalid in (((0, "ML"),), ((0, "ML"), (0, "DH")), ((1, "ML"), (0, "DH")),
                        ((False, "ML"), (3, "DH")), ((0, "ML"), (4, "DH"))):
            with self.assertRaises(ValueError):
                Incident(Seal(peers=invalid))
        roster = ((0, "DL"), (1, "MH"), (2, "ML"), (3, "DH"))
        for count in (2, 3, 4):
            hold = Incident(Seal(peers=roster[:count]))
            before = hold.delivered
            self.assertEqual(len(before), count)
            self.assertFalse(hold.resume(cursors=before[:-1]))
            self.assertTrue(hold.resume())
            effects = hold.installed.effects
            ready = ((0, effects[2:3]),) + tuple((slot, ()) for slot in hold.slots[1:])
            for bad in (ready[::-1], ready[:-1], ((0, effects[3:]),) + ready[1:]):
                with self.assertRaises(ValueError):
                    hold.drain(bad)
                self.assertEqual(hold.delivered, before)
            partial = hold.drain(ready)
            with self.assertRaises(ValueError):
                hold.drain(ready)  # duplicate ACK cannot skip a later effect
            rest = hold.drain()
            self.assertEqual(len(rest), count)
            for old, ack, final in zip(before, partial, rest):
                self.assertEqual(old + ack + final, effects)
            self.assertEqual(hold.drain(), ((),)*count)

    def test_invalid_results_and_retries_never_refund(self):
        for lost in (2, 3):
            hold = Incident()
            self.assertFalse(hold.resume(stop=11))
            # Reader loss invalidates a dependent suffix. The trusted writer
            # can discard those results, but the dispatches remain in spent.
            hold.discard_suffix(lost)
            self.assertEqual(hold.resume(), lost == 2)
            self.assertEqual(hold.spent, 48 if lost == 2 else 11)
        hold = Incident()
        for _ in range(3):
            self.assertFalse(hold.resume(stop=9, abort=True))
        self.assertEqual((hold.spent, len(hold.private)), (12, 9))
        self.assertFalse(hold.resume())
        self.assertIsNone(hold.installed)


if __name__ == "__main__":
    unittest.main()
