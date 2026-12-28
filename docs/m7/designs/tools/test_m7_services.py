"""S102 offline reference for optional magic in everyday services.

The catalogue takes resolved operation identities and edges from the cook.
In the clinic settlement fixture the buyer is the patient and payer. S107
separately exercises a bounded change to ferry lighting. Both cases use
one lot at an integer price with no fee or carried fraction.
The Valley fixture abbreviates IDs in the single valley: namespace.
"""
from dataclasses import dataclass, replace
from itertools import combinations
import unittest


ALTERNATIVES = {
    "healing": "ordinary care", "lighting": "oil lamps", "travel": "carriage",
    "storage": "cellar", "water": "well", "enchantment": "smith",
    "flight": "ground courier", "divination": "eyewitness",
}
ALL = tuple(sorted(ALTERNATIVES))
SELECTIVE = ("healing", "lighting")
VISIT = "traveling healer"
# The native waystone always requires travel, even if a recipe omits that edge.
OPERATIONS = {**{name: name for name in ALL}, "waystone": "travel",
              **{route: None for route in ALTERNATIVES.values()}}
LINKS = {VISIT: ("healing", "house call"), "house call": ("waystone",)}
ROUTES = (*ALL, *ALTERNATIVES.values(), VISIT)


def policy(names=None, definitions=ALL):
    """An empty list is valid. Missing or invalid declarations fail as a whole."""
    if type(names) not in (list, tuple):
        raise ValueError("expected service list")
    if any(type(name) is not str or name not in definitions for name in names):
        raise ValueError("unknown service")
    if len(set(names)) != len(names):
        raise ValueError("duplicate service")
    return tuple(sorted(names))


def requires(route, links=LINKS, operations=OPERATIONS, path=()):
    if route in path:
        raise ValueError("dependency cycle")
    children = links.get(route, ())
    if route not in operations and not children:
        raise ValueError("unresolved service")
    permission = operations.get(route)
    needed = set() if permission is None else {permission}
    for child in children:
        needed.update(requires(child, links, operations, path + (route,)))
    return needed


@dataclass(frozen=True)
class Catalogue:
    """One immutable cook. The caller must replace it on any definition/edge edit."""
    definitions: frozenset
    rows: tuple
    mandatory: tuple

    def select(self, allowed):
        enabled = set(policy(allowed, self.definitions))
        admitted = tuple(route for route, needed in self.rows if needed <= enabled)
        if any(choices.isdisjoint(admitted) for choices in self.mandatory):
            raise ValueError("unresolved mandatory route")
        return admitted


def compile_catalogue(links=LINKS, mandatory=(), *, operations=OPERATIONS, routes=ROUTES):
    """Iterative postorder. Resolve each reachable node once even on shared diamonds."""
    routes = tuple(routes)
    choices = tuple(frozenset(group) for group in mandatory)
    known = set(routes)
    if any(not group or not group <= known for group in choices):
        raise ValueError("unresolved mandatory route")
    complete, active = {}, set()

    def enter(node):
        if node in active:
            raise ValueError("dependency cycle")
        # An empty iterator is truthy. Pin a single-pass edge list before
        # deciding whether this otherwise unknown operation is a recipe.
        children = tuple(links.get(node, ()))
        if node not in operations and not children:
            raise ValueError("unresolved service")
        permission = operations.get(node)
        active.add(node)
        return node, iter(children), set() if permission is None else {permission}

    for route in routes:
        if route in complete:
            continue
        stack = [enter(route)]
        while stack:
            node, children, needed = stack[-1]
            try:
                child = next(children)
            except StopIteration:
                complete[node] = frozenset(needed)
                active.remove(node)
                stack.pop()
                if stack:
                    stack[-1][2].update(needed)
            else:
                if child in complete:
                    needed.update(complete[child])
                else:
                    stack.append(enter(child))
    return Catalogue(frozenset(operations.values()) - {None},
                     tuple((r, complete[r]) for r in routes), choices)


def catalogue(allowed, links=LINKS, mandatory=(), *, operations=OPERATIONS, routes=ROUTES):
    """Check alternative membership only. In-world feasibility is a separate gate."""
    # The tiny Valley catalogue is faster to walk once than to allocate the
    # full plan. Bound recursion by the number of nodes with outgoing edges.
    if (len(links) <= 2 and not mandatory
            and all(type(edges) in (tuple, list) for edges in links.values())):
        enabled = set(policy(allowed, set(operations.values()) - {None}))
        return tuple(r for r in routes if requires(r, links, operations) <= enabled)
    return compile_catalogue(links, mandatory, operations=operations, routes=routes).select(allowed)


def can_visit(allowed, departure, destination):
    """Both jurisdictions must permit this traveling healer."""
    joint = set(policy(departure)) & set(policy(destination))
    return VISIT in catalogue(allowed) and requires(VISIT) <= joint


@dataclass(frozen=True)
class Cost:
    minor: int
    pr1: int = 0
    catalyst: int = 0
    dressing: int = 0

    def __post_init__(self):
        units = (self.minor, self.pr1, self.catalyst, self.dressing)
        if any(type(n) is not int or not 0 <= n < 2**32 for n in units):
            raise ValueError("invalid units")
        if not self.minor or not any(units[1:]):
            raise ValueError("missing price or input")


# The toll-free waystone consumes one additional unit from the healer's pool.
HEAL = Cost(3, pr1=2, catalyst=1)
CARE = {"healing": HEAL, VISIT: replace(HEAL, pr1=HEAL.pr1 + 1),
        "ordinary care": Cost(4, dressing=1)}


@dataclass(frozen=True)
class Scope:
    """Resolved local identities. Equal seeds, prices and versions do not bind an order."""
    world: str = "valley"
    branch: str = "main"
    realm: str = "valley realm"
    provider: str = "quay clinic"

    def __post_init__(self):
        if any(type(k) is not str or not k for k in
               (self.world, self.branch, self.realm, self.provider)):
            raise ValueError("invalid clinic scope")


@dataclass(frozen=True)
class Ticket:
    buyer: str
    sequence: int
    selection: tuple
    generation: int
    revision: int
    expires: int
    slot: int
    route: str
    cost: Cost
    scope: Scope

    @property
    def key(self):
        return self.buyer, self.sequence

    def validate(self):
        if (type(self.scope) is not Scope or type(self.route) is not str
                or type(self.buyer) is not str or type(self.cost) is not Cost
                or type(self.selection) is not tuple
                or any(type(n) is not int for n in
                       (self.generation, self.revision, self.sequence, self.slot, self.expires))):
            raise ValueError("invalid ticket")


@dataclass(frozen=True)
class Receipt:
    ticket: Ticket
    paid: int
    fee: int = 0


@dataclass(frozen=True)
class Clinic:
    allowed: tuple
    generation: int = 1
    revision: int = 1
    tick: int = 0
    closes: int = 12
    online: bool = True
    licensed: bool = False
    permits: tuple = ((), ())
    passages: tuple = ()
    slots: tuple = (None, None)
    pr1: int = 0
    catalysts: int = 0
    dressings: int = 1
    balances: tuple = (("Ada", 10), ("Ben", 10))
    earnings: int = 0
    history: tuple = ()
    scope: Scope = Scope()

    @classmethod
    def stocked(cls, allowed):
        """Only the Valley's Day-1 clinic with a healer receives magic inputs."""
        if "healing" in allowed:
            return cls(allowed, licensed=True, pr1=5, catalysts=1)
        return cls(allowed)

    def __post_init__(self):
        if (type(self.scope) is not Scope or type(self.history) is not tuple
                or type(self.slots) is not tuple):
            raise ValueError("foreign clinic history")
        if any(type(n) is not int or not 0 < n < 2**64 for n in (self.generation, self.revision)):
            raise ValueError("invalid generation or revision")
        seen = set()
        generation = revision = paid = 0
        selection = None
        for receipt in self.history:
            if type(receipt) is not Receipt or type(receipt.ticket) is not Ticket:
                raise ValueError("malformed clinic history")
            ticket = receipt.ticket
            ticket.validate()
            if ticket.scope != self.scope:
                raise ValueError("foreign clinic history")
            # This fixture retains the occupied slot through the entire
            # opening. Check the terms at sale, even after a policy change.
            if (not 0 < ticket.sequence < 2**64 or not 0 <= ticket.slot < len(self.slots)
                    or self.slots[ticket.slot] != ticket.key
                    or type(self.slots[ticket.slot][1]) is not int
                    or not 0 < ticket.generation <= self.generation or ticket.generation < generation
                    or ticket.generation == generation and ticket.selection != selection
                    or not revision < ticket.revision < self.revision
                    or ticket.expires != self.closes or ticket.cost != CARE.get(ticket.route)
                    or ticket.selection != policy(ticket.selection)
                    or not requires(ticket.route) <= set(ticket.selection)
                    or ticket.generation == self.generation and ticket.selection != self.allowed):
                raise ValueError("inconsistent clinic order")
            generation, revision, selection = ticket.generation, ticket.revision, ticket.selection
            if (ticket.key in seen
                    or type(receipt.paid) is not int or receipt.paid != ticket.cost.minor
                    or type(receipt.fee) is not int or receipt.fee != 0):
                raise ValueError("invalid clinic receipt")
            seen.add(ticket.key)
            paid += receipt.paid
        if (self.passages != tuple(r.ticket.key for r in self.history if r.ticket.route == VISIT)
                or any(type(sequence) is not int for _, sequence in self.passages)):
            raise ValueError("inconsistent healing passages")
        if self.allowed != policy(self.allowed):
            raise ValueError("expected resolved selection")
        if len(self.permits) != 2 or any(policy(p, self.allowed) != p for p in self.permits):
            raise ValueError("invalid border permissions")
        for n in (self.pr1, self.catalysts, self.dressings):
            if type(n) is not int or not 0 <= n < 2**32:
                raise ValueError("invalid stock")
        if "healing" not in self.allowed and (self.pr1 or self.catalysts or self.licensed):
            raise ValueError("unresolved magic inputs")
        if any(type(n) is not int or not 0 <= n < 2**64 for n in
               (self.tick, self.closes, self.earnings, *(n for _, n in self.balances))):
            raise ValueError("invalid clock or balance")
        if self.earnings < paid:
            raise ValueError("missing clinic earnings")
        if len(dict(self.balances)) != len(self.balances):
            raise ValueError("ambiguous account")
        if type(self.licensed) is not bool or type(self.online) is not bool:
            raise ValueError("invalid authority")

    def migrate(self, names):
        allowed = policy(names)
        if allowed == self.allowed:
            return self
        # No inventory conversions in this fixture. Require spent inputs and
        # retire the healer's license on removal. Adding a permission grants none.
        permits = tuple(tuple(name for name in p if name in allowed) for p in self.permits)
        return replace(self, allowed=allowed, permits=permits, generation=self.generation + 1,
                       licensed=self.licensed and "healing" in allowed)

    def set_online(self, online):
        if online is self.online:
            return self
        return replace(self, online=online, revision=self.revision + 1)

    def set_license(self, licensed):
        if licensed is self.licensed:
            return self
        return replace(self, licensed=licensed, revision=self.revision + 1)

    def set_permits(self, departure, destination):
        permits = policy(departure), policy(destination)
        if permits == self.permits:
            return self
        return replace(self, permits=permits, revision=self.revision + 1)

    def deliver_catalyst(self):
        return replace(self, catalysts=self.catalysts + 1, revision=self.revision + 1)

    def quote(self, buyer, sequence, slot, route):
        if (type(sequence) is not int or not 0 < sequence < 2**64 or type(slot) is not int
                or not 0 <= slot < len(self.slots) or buyer not in dict(self.balances)
                or route not in CARE):
            raise ValueError("invalid request")
        if not self.online or self.tick >= self.closes or self.slots[slot] is not None:
            return None
        # The resolved catalogue is validated as a whole before activation.
        # Only the requested route and its transitive edges matter at quote.
        needed = requires(route)
        if needed and (not self.licensed or not needed.issubset(self.allowed)):
            return None
        if route == VISIT and any(not needed.issubset(border) for border in self.permits):
            return None
        cost = CARE[route]
        if cost.pr1 > self.pr1 or cost.catalyst > self.catalysts or cost.dressing > self.dressings:
            return None
        return Ticket(buyer, sequence, self.allowed, self.generation, self.revision,
                      self.closes, slot, route, cost, self.scope)

    def fill(self, approved, submitted=None):
        """The trusted order comes from the buyer. A provider can only echo it."""
        ticket = approved if submitted is None else submitted
        approved.validate()
        if submitted is not None:
            ticket.validate()
        if ticket != approved or ticket.scope != self.scope:
            return self, None
        for receipt in self.history:
            if receipt.ticket.key == ticket.key:
                if receipt.ticket != ticket:
                    raise ValueError("ticket reused with different terms")
                return self, receipt
        current = self.quote(ticket.buyer, ticket.sequence, ticket.slot, ticket.route)
        balances = dict(self.balances)
        if current != ticket or balances[ticket.buyer] < ticket.cost.minor:
            return self, None
        cost = ticket.cost
        receipt = Receipt(ticket, cost.minor)
        slots = list(self.slots)
        slots[ticket.slot] = ticket.key
        balances[ticket.buyer] -= cost.minor
        passages = self.passages + (ticket.key,) if ticket.route == VISIT else self.passages
        return replace(self, revision=self.revision + 1, slots=tuple(slots), pr1=self.pr1 - cost.pr1,
                       catalysts=self.catalysts - cost.catalyst,
                       dressings=self.dressings - cost.dressing,
                       balances=tuple(balances.items()), earnings=self.earnings + cost.minor,
                       passages=passages, history=self.history + (receipt,)), receipt


class ServicePolicyTests(unittest.TestCase):
    def test_single_pass_dependency_cannot_disappear_on_second_route(self):
        for routes in (("visit", "carriage"), ("carriage", "visit")):
            for selection in ((), ("travel",)):
                edges = {"visit": iter(("waystone",)), "carriage": ("visit",)}
                self.assertEqual(catalogue(selection, edges, routes=routes),
                                 routes if selection else ())
        for mandatory in ((), (("visit",),)):
            with self.assertRaisesRegex(ValueError, "unresolved service"):
                catalogue(ALL, {"visit": iter(())}, mandatory, routes=("visit",))

    def test_shared_recipe_paths_and_definition_edits(self):
        class Visits(dict):
            reads = 0

            def get(self, key, default=None):
                self.reads += 1
                return super().get(key, default)

        # Two nodes per layer sharing both children. Each path ends in healing
        # or travel. Count exact node reads, including both leaves.
        links = Visits()
        routes = ("healing", "travel")
        for i in range(10):
            new = (f"left{i}", f"right{i}")
            links[new[0]] = links[new[1]] = routes
            routes = new
        scalar = tuple((r, requires(r, links)) for r in routes)
        self.assertEqual(links.reads, 4094)
        links.reads = 0
        plan = compile_catalogue(links, routes=routes)
        self.assertEqual(links.reads, 22)
        self.assertEqual(plan.rows, scalar)
        for n in range(9):
            for names in combinations(ALL, n):
                self.assertEqual(plan.select(names), tuple(r for r, s in scalar if s <= set(names)))
        links["right0"] = ("missing",)
        self.assertRaisesRegex(ValueError, "unresolved", compile_catalogue, links, routes=routes)
        links["right0"] = routes
        self.assertRaisesRegex(ValueError, "cycle", compile_catalogue, links, routes=routes)
        self.assertEqual(plan.select(ALL), routes)
        links["right0"] = ("flight",)
        self.assertEqual(compile_catalogue(links, routes=routes).select(("healing", "travel")), ())

    def test_deep_route_and_single_pass_mandatory_sets(self):
        links = {str(i): (str(i + 1),) for i in range(2000)}
        links["2000"] = ("waystone",)
        self.assertEqual(catalogue(("travel",), links, (iter(("0",)),), routes=iter(("0",))), ("0",))
        self.assertRaisesRegex(ValueError, "mandatory", catalogue, (), links,
                               (iter(("0",)),), routes=iter(("0",)))
        links["2000"] = ("0",)
        self.assertRaisesRegex(ValueError, "cycle", compile_catalogue, links, routes=("0",))

    def test_every_subset_has_exactly_the_requested_magic_and_independent_alternatives(self):
        self.assertEqual(len(ALL), 8)
        seen = set()
        for size in range(9):
            for names in combinations(ALL, size):
                with self.subTest(names=names):
                    allowed = policy(list(reversed(names)))
                    self.assertEqual(allowed, names)
                    expected = set(names) | set(ALTERNATIVES.values())
                    if "healing" in names and "travel" in names:
                        expected.add(VISIT)
                    self.assertCountEqual(catalogue(allowed), expected)
                    clinic = Clinic.stocked(allowed)
                    self.assertEqual((clinic.pr1, clinic.catalysts),
                                     (5, 1) if "healing" in names else (0, 0))
                    care = clinic.quote("Ada", 1, 0, "ordinary care")
                    after, receipt = clinic.fill(care)
                    self.assertEqual(receipt, Receipt(care, 4))
                    self.assertEqual((after.pr1, after.catalysts, after.dressings),
                                     (clinic.pr1, clinic.catalysts, 0))
                    seen.add(allowed)
        self.assertEqual(len(seen), 256)

    def test_absent_definitions_and_private_techniques(self):
        plain = {"hill:climb": None}
        self.assertEqual(catalogue([], {}, operations=plain, routes=tuple(plain)), ("hill:climb",))
        with self.assertRaises(ValueError):
            catalogue(["healing"], {}, operations=plain, routes=tuple(plain))
        # A personal ability needs no public provider or Valley definition.
        operations = {**plain, "self float": "hill:float", "passenger": "hill:carry"}
        links = {"passenger": ("self float",)}
        for selection, routes in (([], ("hill:climb",)), (["hill:carry"], ("hill:climb",)),
                                  (["hill:float"], ("hill:climb", "self float")),
                                  (["hill:float", "hill:carry"], tuple(operations))):
            self.assertEqual(catalogue(selection, links, operations=operations, routes=tuple(operations)),
                             routes)

    def test_empty_selective_and_widespread(self):
        with self.assertRaises(ValueError):
            policy()
        self.assertEqual(catalogue(policy([])), ("ordinary care", "oil lamps", "carriage", "cellar",
                                                 "well", "smith", "ground courier", "eyewitness"))
        self.assertIn("healing", catalogue(SELECTIVE))
        self.assertIn("lighting", catalogue(SELECTIVE))
        self.assertNotIn(VISIT, catalogue(SELECTIVE))
        self.assertIn(VISIT, catalogue(ALL))

    def test_nested_effects_cannot_hide_in_an_ordinary_route(self):
        self.assertEqual(requires(VISIT), {"healing", "travel"})
        remote = dict(LINKS, healing=("house call",))
        self.assertNotIn("healing", catalogue(SELECTIVE, remote))
        self.assertNotIn("healing", catalogue(("travel",), remote))
        self.assertIn("healing", catalogue(ALL, remote))
        links = dict(LINKS, carriage=("house call",))
        self.assertNotIn("carriage", catalogue(SELECTIVE, links))
        self.assertIn("carriage", catalogue(("travel",), links))
        self.assertNotIn(VISIT, catalogue(SELECTIVE, dict(LINKS, waystone=())))
        for dependency in ("missing", "house call"):
            with self.assertRaises(ValueError):
                catalogue(ALL, dict(LINKS, waystone=(dependency,)))

    def test_required_house_call_needs_an_authored_way_to_reach_the_patient(self):
        for choices in ((VISIT,), (VISIT, "unresolved"), ()):
            with self.subTest(choices=choices), self.assertRaises(ValueError):
                catalogue(SELECTIVE, mandatory=(choices,))
        # Require one complete branch. A carriage alone cannot treat the patient.
        routes = (*ROUTES, "road visit")
        links = {**LINKS, "road visit": ("healing", "carriage")}
        mandatory = ((VISIT, "road visit"),)
        admitted = catalogue(SELECTIVE, links, mandatory, routes=routes)
        self.assertIn("road visit", admitted)
        self.assertNotIn(VISIT, admitted)
        with self.assertRaises(ValueError):
            catalogue([], links, mandatory, routes=routes)
        self.assertIn(VISIT, catalogue(ALL, mandatory=((VISIT,),)))

    def test_border_rights_can_narrow_but_never_expand_a_world_selection(self):
        self.assertTrue(can_visit(ALL, ("travel", "healing"), ("healing", "travel")))
        self.assertFalse(can_visit(SELECTIVE, ALL, ALL))
        self.assertFalse(can_visit(ALL, SELECTIVE, ALL))
        self.assertFalse(can_visit(ALL, ALL, SELECTIVE))
        self.assertFalse(can_visit(ALL, ALL, ("travel",)))

    def test_invalid_policy_cannot_replace_prior_world(self):
        world = Clinic.stocked(SELECTIVE)
        self.assertEqual(world.migrate(["lighting", "healing"]), world)
        for names in ("healing", None, ["healing", "typo"], ["healing"] * 2, [True], ["*"]):
            with self.subTest(names=names), self.assertRaises(ValueError):
                world.migrate(names)
        self.assertEqual(world, Clinic.stocked(SELECTIVE))


class ClinicTests(unittest.TestCase):
    def test_restore_cannot_replay_changed_terms_or_reorder_grants(self):
        start = Clinic.stocked(ALL)
        paid, first = start.fill(start.quote("Ada", 1, 0, "healing"))
        end, second = paid.fill(paid.quote("Ben", 1, 1, "ordinary care"))
        for change in (dict(slot=1), dict(slot=-1), dict(sequence=0), dict(route="missing"),
                       dict(selection=()), dict(revision=paid.revision), dict(generation=2),
                       dict(cost=Cost(3, catalyst=1)), dict(expires=0)):
            fake = replace(first, ticket=replace(first.ticket, **change))
            self.assertRaises(ValueError, replace, paid, history=(fake,))
        self.assertRaises(ValueError, replace, paid, slots=(("Ada", True), None))
        self.assertRaises(ValueError, replace, end, earnings=first.paid)
        self.assertRaises(ValueError, replace, end, history=(second, first))
        self.assertEqual(end.fill(first.ticket), (end, first))

    def test_restore_refuses_ambiguous_receipts_and_phantom_passages(self):
        start = Clinic.stocked(ALL).set_permits(ALL, ALL)
        paid, receipt = start.fill(start.quote("Ada", 1, 0, VISIT))
        for history in ((receipt, receipt), (replace(receipt, paid=4),),
                        (replace(receipt, fee=False),), (None,)):
            self.assertRaises(ValueError, replace, paid, history=history)
        self.assertRaises(ValueError, replace, paid, passages=())
        self.assertRaises(ValueError, replace, paid, passages=(("Ada", True),))
        self.assertRaises(ValueError, replace, start, passages=paid.passages)
        self.assertEqual(paid.fill(receipt.ticket), (paid, receipt))

    def test_other_lineages_and_providers_cannot_spend_or_read_an_order(self):
        start = Clinic.stocked(ALL)
        order = start.quote("Ada", 1, 0, "ordinary care")
        paid, receipt = start.fill(order)
        for field in ("world", "branch", "realm", "provider"):
            other = replace(start, scope=replace(start.scope, **{field: "other"}))
            foreign = other.quote("Ada", 1, 0, "ordinary care")
            self.assertEqual(other.fill(order), (other, None))
            self.assertEqual(paid.fill(foreign), (paid, None))
            self.assertEqual(paid.fill(order), (paid, receipt))
            with self.assertRaisesRegex(ValueError, "foreign"):
                replace(paid, scope=other.scope)

    def test_travel_and_treatment_compete_for_the_same_power(self):
        clinic = replace(Clinic.stocked(ALL).set_permits(ALL, ALL), pr1=2)
        self.assertIsNone(clinic.quote("Ada", 1, 0, VISIT))
        self.assertIsNotNone(clinic.quote("Ada", 1, 0, "healing"))
        ready = replace(clinic, pr1=3)
        request = ready.quote("Ada", 1, 0, VISIT)
        self.assertEqual(clinic.fill(request), (clinic, None))
        paid, _ = ready.fill(request)
        self.assertEqual((paid.pr1, paid.catalysts, paid.earnings), (0, 0, 3))

    def test_clinic_cannot_swap_buyer_slot_or_method_and_local_law_can_narrow_access(self):
        start = Clinic.stocked(ALL)
        ticket = start.quote("Ada", 1, 0, "healing")
        for alternative in (replace(ticket, buyer="Ben"), replace(ticket, slot=1),
                            start.quote("Ada", 1, 0, "ordinary care")):
            self.assertIsNotNone(start.fill(alternative)[1])
            self.assertEqual(start.fill(ticket, alternative), (start, None))
        suspended = start.set_license(False)
        self.assertIsNone(suspended.quote("Ada", 2, 0, "healing"))
        self.assertEqual(suspended.fill(ticket), (suspended, None))
        self.assertIsNotNone(suspended.quote("Ada", 2, 0, "ordinary care"))
        resumed = suspended.set_license(True)
        self.assertEqual(resumed.fill(ticket), (resumed, None))

    def test_expiry_is_exclusive_and_does_not_undo_a_completed_sale(self):
        start = Clinic.stocked(ALL)
        ticket = start.quote("Ada", 1, 0, "healing")
        before = replace(start, tick=ticket.expires - 1)
        after, receipt = before.fill(ticket)
        self.assertEqual(receipt, Receipt(ticket, 3))
        expired = replace(start, tick=ticket.expires)
        self.assertEqual(expired.fill(ticket), (expired, None))
        closed = replace(after, tick=ticket.expires)
        self.assertEqual(closed.fill(ticket), (closed, receipt))

    def test_destination_suspends_permit_between_booking_and_passage(self):
        open_border = Clinic.stocked(ALL).set_permits(ALL, ALL)
        booking = open_border.quote("Ada", 1, 0, VISIT)
        traveled, receipt = open_border.fill(booking)
        self.assertEqual((traveled.passages, receipt), ((booking.key,), Receipt(booking, 3)))
        self.assertEqual(traveled.fill(booking), (traveled, receipt))
        suspended = open_border.set_permits(ALL, SELECTIVE)
        self.assertIsNone(suspended.quote("Ada", 2, 0, VISIT))
        self.assertEqual(suspended.fill(booking), (suspended, None))
        self.assertEqual((suspended.passages, suspended.earnings), ((), 0))
        local = suspended.quote("Ada", 2, 0, "ordinary care")
        after, receipt = suspended.fill(local)
        self.assertEqual((after.passages, receipt), ((), Receipt(local, 4)))

    def test_serial_grant_exhausts_catalyst_then_explicit_ordinary_care(self):
        start = Clinic.stocked(SELECTIVE)
        first = start.quote("Ada", 1, 0, "healing")
        second = start.quote("Ben", 1, 1, "healing")
        self.assertIsNotNone(second)
        after, receipt = start.fill(first)
        self.assertEqual(receipt, Receipt(first, 3, 0))
        self.assertEqual(after, replace(start, revision=2, pr1=3, catalysts=0, slots=(("Ada", 1), None),
                                        balances=(("Ada", 7), ("Ben", 10)), earnings=3,
                                        history=(receipt,)))
        self.assertEqual(after.fill(second), (after, None))
        self.assertIsNone(after.quote("Ben", 2, 1, "healing"))
        ordinary = after.quote("Ben", 2, 1, "ordinary care")
        end, other = after.fill(ordinary)
        self.assertEqual(other, Receipt(ordinary, 4))
        self.assertEqual(end, replace(after, revision=3, slots=(("Ada", 1), ("Ben", 2)), dressings=0,
                                      balances=(("Ada", 7), ("Ben", 6)), earnings=7,
                                      history=(receipt, other)))
        self.assertEqual(end.fill(first), (end, receipt))
        self.assertEqual(end.fill(ordinary), (end, other))

    def test_restock_does_not_revive_a_losing_quote(self):
        start = Clinic.stocked(SELECTIVE)
        pending = start.quote("Ben", 1, 1, "healing")
        after, _ = start.fill(start.quote("Ada", 1, 0, "healing"))
        resupplied = after.deliver_catalyst()
        self.assertEqual(resupplied, replace(after, catalysts=1, revision=3))
        self.assertEqual(resupplied.fill(pending), (resupplied, None))
        fresh = resupplied.quote("Ben", 2, 1, "healing")
        end, receipt = resupplied.fill(fresh)
        self.assertEqual(receipt, Receipt(fresh, 3))
        self.assertEqual((end.pr1, end.catalysts, end.earnings), (1, 0, 6))

    def test_cost_and_stock_must_be_bounded_integer_units(self):
        for bad in (-1, True, 1.5, 2**32):
            with self.subTest(value=bad), self.assertRaises(ValueError):
                Clinic(ALL, pr1=bad)
            with self.subTest(value=bad), self.assertRaises(ValueError):
                Cost(3, catalyst=bad)
        with self.assertRaises(ValueError):
            Cost(3)
        with self.assertRaises(ValueError):
            Clinic(ALL, catalysts=2**32 - 1).deliver_catalyst()
        with self.assertRaises(ValueError):
            Clinic(ALL, balances=(("Ada", True),))
        with self.assertRaises(ValueError):
            Clinic(ALL, balances=(("Ada", 1), ("Ada", 10)))
        full = Clinic(ALL, earnings=2**64 - 1)
        with self.assertRaises(ValueError):
            full.fill(full.quote("Ada", 1, 0, "ordinary care"))
        self.assertEqual(full.history, ())

    def test_disabled_service_cannot_be_injected_at_grant(self):
        mundane = Clinic.stocked(policy([]))
        injected = Clinic.stocked(ALL).quote("Ada", 1, 0, "healing")
        self.assertIsNone(mundane.quote("Ada", 1, 0, "healing"))
        self.assertEqual(mundane.fill(injected), (mundane, None))
        self.assertEqual(mundane.fill(replace(injected, selection=())), (mundane, None))
        # Same generation number and terms, different world selection.
        selective = Clinic.stocked(SELECTIVE)
        self.assertEqual(selective.fill(injected), (selective, None))
        care = mundane.quote("Ada", 2, 0, "ordinary care")
        after, receipt = mundane.fill(care)
        self.assertEqual(receipt.paid, 4)
        self.assertEqual((after.pr1, after.catalysts, after.dressings), (0, 0, 0))

    def test_quote_is_rechecked_for_funds_inputs_terms_and_slot(self):
        start = Clinic.stocked(ALL)
        ticket = start.quote("Ada", 1, 0, "healing")
        for world in (replace(start, pr1=1), replace(start, catalysts=0),
                      replace(start, balances=(("Ada", 2), ("Ben", 10)))):
            self.assertEqual(world.fill(ticket), (world, None))
        for cost in (Cost(1, pr1=2, catalyst=1), Cost(3, pr1=2), Cost(3, catalyst=1)):
            self.assertEqual(start.fill(replace(ticket, cost=cost)), (start, None))
        taken, _ = start.fill(start.quote("Ben", 1, 0, "ordinary care"))
        self.assertEqual(taken.fill(ticket), (taken, None))
        self.assertIsNone(taken.quote("Ada", 2, 1, "ordinary care"))
        self.assertIsNotNone(taken.quote("Ada", 2, 1, "healing"))

    def test_removal_requires_settled_inputs_and_reenable_grants_no_supply_or_rights(self):
        start = replace(Clinic.stocked(SELECTIVE), pr1=2)
        with self.assertRaises(ValueError):
            start.migrate([])
        paid, receipt = start.fill(start.quote("Ada", 1, 0, "healing"))
        mundane = paid.migrate([])
        self.assertEqual(mundane.fill(receipt.ticket), (mundane, receipt))
        with self.assertRaises(ValueError):
            mundane.deliver_catalyst()
        restored = mundane.migrate(SELECTIVE)
        self.assertEqual((restored.licensed, restored.pr1, restored.catalysts), (False, 0, 0))
        self.assertIsNone(restored.quote("Ben", 1, 1, "healing"))
        self.assertIsNotNone(restored.quote("Ben", 1, 1, "ordinary care"))

    def test_removed_travel_permits_do_not_return_after_migration(self):
        start = Clinic.stocked(ALL).set_permits(ALL, ALL)
        restricted = start.migrate(SELECTIVE)
        self.assertEqual(restricted.permits, (SELECTIVE, SELECTIVE))
        restored = restricted.migrate(ALL)
        self.assertIsNone(restored.quote("Ada", 1, 0, VISIT))
        renewed = restored.set_permits(ALL, ALL)
        self.assertIsNotNone(renewed.quote("Ada", 1, 0, VISIT))

    def test_selection_round_trip_does_not_revive_old_quote(self):
        original = Clinic.stocked(SELECTIVE)
        paid, receipt = original.fill(original.quote("Ada", 1, 0, "ordinary care"))
        pending = paid.quote("Ben", 1, 1, "healing")
        revoked = paid.migrate(("healing",))
        self.assertIsNotNone(revoked.quote("Ben", 2, 1, "healing"))
        self.assertEqual(revoked.fill(pending), (revoked, None))
        restored = revoked.migrate(SELECTIVE)
        self.assertEqual(restored.fill(pending), (restored, None))
        self.assertEqual(restored.fill(receipt.ticket), (restored, receipt))
        self.assertEqual(restored, replace(paid, generation=3))
        fresh = restored.quote("Ben", 2, 1, "healing")
        self.assertEqual(restored.fill(fresh)[1], Receipt(fresh, 3))
        self.assertEqual(original, Clinic.stocked(SELECTIVE))

    def test_outage_preserves_history_and_replay_requires_exact_terms(self):
        start = Clinic.stocked(ALL)
        ticket = start.quote("Ada", 1, 0, "healing")
        paid, receipt = start.fill(ticket)
        pending = paid.quote("Ben", 1, 1, "ordinary care")
        closed = paid.set_online(False)
        self.assertEqual(closed.fill(pending), (closed, None))
        self.assertEqual(closed.fill(ticket), (closed, receipt))
        with self.assertRaises(ValueError):
            closed.fill(replace(ticket, slot=1))
        reopened = closed.set_online(True)
        self.assertEqual(reopened, replace(paid, revision=4))
        self.assertEqual(reopened.fill(pending), (reopened, None))
        fresh = reopened.quote("Ben", 2, 1, "ordinary care")
        end, other = reopened.fill(fresh)
        self.assertEqual(other, Receipt(fresh, 4))
        replay, _ = start.fill(ticket)
        replay = replay.set_online(False).set_online(True)
        self.assertEqual(replay.fill(fresh), (end, other))


@dataclass(frozen=True)
class FerrySource:
    """S107. Only the exact revision and one authorized change may publish."""
    revision: int = 1
    lighting: int = 3
    oil: int = 4

    def __post_init__(self):
        if (type(self.revision) is not int or not 0 < self.revision < 2**64
                or any(type(n) is not int or not 0 < n < 2**32 for n in (self.lighting, self.oil))):
            raise ValueError("invalid ferry revision or price")

    def apply(self, revision, changes):
        if (type(revision) is not int or self.revision != revision
                or self.lighting != 3 or self.oil != 4
                or changes != (("valley:ferry/night", "lighting", 3, 2),)
                or any(type(v) is not int for v in changes[0][2:])):
            raise ValueError("stale or out-of-scope edit")
        return replace(self, revision=revision+1, lighting=2)

    def undo(self, before):
        if before.apply(before.revision, EDIT) != self:
            raise ValueError("stale undo")
        return replace(before, revision=self.revision+1)

    def preview(self, allowed):
        return FerryPreview(self, policy(allowed))


@dataclass(frozen=True)
class FerryQuote:
    branch: object
    source: FerrySource
    selection: tuple
    route: str
    price: int


class FerryPreview:
    """Each launch owns its stock, receipts and a new, preview-only identity."""
    def __init__(self, source, selection):
        self.source = source
        self.selection = selection
        self._branch = object()
        self._issued = {}
        self.magic = "lighting" in catalogue(selection)
        self.power, self.catalyst, self.oil = (5, 1, 1) if self.magic else (0, 0, 1)
        self.payments = []

    def quote(self, route):
        if type(route) is not str:
            return None
        if route == "lighting" and self.magic:
            price = self.source.lighting
        elif route == "oil":
            price = self.source.oil
        else:
            return None
        # Each route has a single unit for sale. Repeated requests can share
        # its immutable approval, but another object's matching terms cannot.
        if route not in self._issued:
            self._issued[route] = FerryQuote(self._branch, self.source, self.selection, route, price)
        return self._issued[route]

    def settle(self, approvals):
        for quote in approvals:
            if (type(quote) is not FerryQuote or quote.branch is not self._branch
                    or type(quote.route) is not str or quote is not self._issued.get(quote.route)
                    or quote.source != self.source or quote.selection != self.selection
                    or len(self.payments) == 2):
                continue
            if quote.route == "lighting" and self.magic and self.power >= 2 and self.catalyst:
                self.power -= 2
                self.catalyst -= 1
                self.payments.append((quote.route, quote.price))
            elif quote.route == "oil" and self.oil:
                self.oil -= 1
                self.payments.append((quote.route, quote.price))
        return self.power, self.catalyst, self.oil, tuple(self.payments)


EDIT = (("valley:ferry/night", "lighting", 3, 2),)


class AuthoringTests(unittest.TestCase):
    def test_ferry_undo_recreates_price_but_never_revives_an_old_approval(self):
        old = FerrySource()
        new = old.apply(1, EDIT)
        restored = new.undo(old)
        redone = restored.apply(3, EDIT)
        for source, price in ((old, 3), (new, 2), (restored, 3), (redone, 2)):
            branch = source.preview(SELECTIVE)
            light = branch.quote("lighting")
            self.assertEqual(branch.settle([light]*2), (3, 0, 1, (("lighting", price),)))
            self.assertEqual(branch.settle([light, branch.quote("oil")]),
                             (3, 0, 0, (("lighting", price), ("oil", 4))))
            plain = source.preview(())
            self.assertEqual(plain.settle([light, plain.quote("lighting")]), (0, 0, 1, ()))
            self.assertEqual(plain.settle([plain.quote("oil")]), (0, 0, 0, (("oil", 4),)))
        stale = [old.preview(SELECTIVE).quote("lighting"), new.preview(SELECTIVE).quote("oil")]
        self.assertEqual(restored.preview(SELECTIVE).settle(stale), (5, 1, 1, ()))
        with self.assertRaises(ValueError):
            restored.apply(1, EDIT)
        with self.assertRaises(ValueError):
            redone.undo(old)

    def test_same_source_and_seed_still_require_fresh_preview_approval(self):
        source = FerrySource().apply(1, EDIT)
        previous = source.preview(SELECTIVE)
        current = source.preview(SELECTIVE)
        light, oil = previous.quote("lighting"), previous.quote("oil")
        self.assertEqual(previous.settle([light]), (3, 0, 1, (("lighting", 2),)))
        fresh = current.quote("lighting")
        rejected = [light, oil, replace(fresh, source=FerrySource()),
                    replace(fresh, selection=ALL), replace(fresh, route="oil"),
                    replace(fresh, price=2.0), (source, SELECTIVE, "lighting")]
        self.assertEqual(current.settle(rejected), (5, 1, 1, ()))
        self.assertEqual(current.settle([fresh, oil]), (3, 0, 1, (("lighting", 2),)))
        self.assertEqual(current.settle([current.quote("oil")]),
                         (3, 0, 0, (("lighting", 2), ("oil", 4))))
        self.assertEqual(previous.settle([]), (3, 0, 1, (("lighting", 2),)))
        self.assertEqual(source, FerrySource(revision=2, lighting=2))

    def test_changing_both_route_and_price_cannot_supply_oil_approval(self):
        branch = FerrySource().preview(SELECTIVE)
        light = branch.quote("lighting")
        changed = replace(light, route="oil", price=4)
        self.assertEqual(branch.settle([changed]), (5, 1, 1, ()))
        oil = branch.quote("oil")
        self.assertEqual(branch.settle([changed, replace(oil)]), (5, 1, 1, ()))
        self.assertEqual(branch.settle([oil, light]), (3, 0, 0, (("oil", 4), ("lighting", 3))))

    def test_reject_extra_or_mismatched_price_writes_as_a_unit(self):
        start = FerrySource()
        for edits in (EDIT*2, EDIT+(("valley:ferry/night", "oil", 4, 1),),
                      (("valley:ferry/day", "lighting", 3, 2),),
                      (("valley:ferry/night", "lighting", 4, 2),),
                      (("valley:ferry/night", "lighting", 3, 2.0),)):
            with self.assertRaises(ValueError):
                start.apply(1, edits)
            self.assertEqual(start, FerrySource())
        with self.assertRaises(ValueError):
            replace(start, oil=5).apply(1, EDIT)
        for bad in (True, 1.0, 0, 2**64):
            with self.assertRaises(ValueError):
                replace(start, revision=bad)
            with self.assertRaises(ValueError):
                start.apply(bad, EDIT)
        for field, price in (("oil", 4.0), ("lighting", 3.0)):
            with self.assertRaises(ValueError):
                replace(start, **{field: price})
        final = replace(start, revision=2**64 - 1)
        with self.assertRaises(ValueError):
            final.apply(final.revision, EDIT)
        self.assertEqual(final.lighting, 3)


if __name__ == "__main__":
    unittest.main()
