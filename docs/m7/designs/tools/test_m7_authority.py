"""Offline SO6 reference cases. No engine, credential or runtime verification."""
from graphlib import CycleError, TopologicalSorter
from itertools import product
import re
from typing import NamedTuple
import unittest

if __package__:
    from . import check_links, m7
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7


def contract(number):
    lines = check_links.prose(m7.design_path(f"m7-d{number}-*.md"))
    return "\n".join(lines).replace("`", "").replace("**", "")


SO, SL, GP, SC, NW = map(contract, (23, 33, 34, 35, 40))


def durable(value):
    if type(value) is not int or not 0 < value < 0xffffffff:
        raise ValueError("invalid durable identity")
    return value


def direct(width, ordinal, bindings):
    """Only the direct living/tombstone lane. Other codes require separate evidence."""
    limit = {15: 25000 + 2048, 17: 100000 + 8192}.get(width, 0)
    if type(ordinal) is not int or not 1 <= ordinal <= limit:
        raise ValueError("not a direct ordinal")
    return durable(bindings.get(ordinal))


def pedigree(rows, certificates):
    """Closed fixture. Certificates come from an independent, already verified source."""
    graph = {}
    for person, parents in rows:
        if durable(person) in graph or type(parents) is not tuple or len(parents) not in (0, 2):
            raise ValueError("ambiguous pedigree")
        graph[person] = tuple(map(durable, parents))
        if certificates.get(person) != parents:
            raise ValueError("missing or conflicting founder/birth record")
    # TopologicalSorter silently adds missing vertices, so check closure first.
    if any(p not in graph for parents in graph.values() for p in parents):
        raise ValueError("unresolved ancestry")
    TopologicalSorter(graph).prepare()
    return graph


def ancestry(graph, subject, depth=4):
    if durable(subject) not in graph:
        raise ValueError("unknown endpoint")
    seen = frontier = {subject}
    for _ in range(depth):
        frontier = {p for v in frontier for p in graph[v]} - seen
        seen = seen | frontier
    return seen


class LineageTests(unittest.TestCase):
    def test_source_profile_before_durable_identity(self):
        caps = re.search(r"1\.\.=([\d,]+) or 1\.\.=([\d,]+) for one-based living ordinals,"
                         r" followed by ([\d,]+) / ([\d,]+) tombstone", SO)
        self.assertIsNotNone(caps)
        self.assertIn("0x7FFF", NW)
        self.assertIn("0x1FFFF", NW)
        mc, da, mt, dt = (int(n.replace(",", "")) for n in caps.groups())
        for width, end in ((15, mc + mt), (17, da + dt)):
            mask = (1 << width) - 1
            for value in (0x7fff, 0x1ffff, 0x80000000, 0xfffffffe):
                self.assertEqual(direct(width, end, {end: value}), value)
            for bad in (-1, 0, True, end + 1, mask - 3, mask - 2, mask - 1, mask, mask + 2):
                self.assertRaises(ValueError, direct, width, bad, {bad: 7})
            self.assertRaises(ValueError, direct, width, 1, {})
        # The same source bits can represent a DA citizen or an MC corrupt code.
        bindings = {0x7fff: 0x80000001, 1: 42}
        self.assertEqual(direct(17, 0x7fff, bindings), 0x80000001)
        self.assertRaises(ValueError, direct, 15, 0x7fff, bindings)

    def test_separate_buffers_and_intersection_at_boundary(self):
        depth, cap = map(int, re.search(
            r"depth-(\d+) BFS .*?two separate (\d+)-entry sets", SO, re.I).groups())
        self.assertEqual((depth, cap), (4, 32))
        rows = {b + i: (b + 2*i, b + 2*i + 1) if i < 16 else ()
                for b in (0, 100) for i in range(1, 32)}
        graph = pedigree(rows.items(), rows.copy())
        left, right = (ancestry(graph, person, depth) for person in (1, 101))
        self.assertEqual(left, set(range(1, 32)))
        self.assertEqual(right, set(range(101, 132)))
        self.assertLess(len(left), cap)
        self.assertGreater(len(left | right), cap)
        for i in left:
            shared = {**rows, 115: (130, i)}
            graph = pedigree(shared.items(), shared.copy())
            self.assertEqual(left & ancestry(graph, 101), {i})
        # Repeated grandparents across branches are valid, even at unequal depths.
        shared = {**rows, 3: (8, 7)}
        graph = pedigree(shared.items(), shared.copy())
        self.assertIn(8, ancestry(graph, 1))
        self.assertRaises(ValueError, ancestry, graph, 99)

    def test_entire_graph_checked_before_search(self):
        rows = {i: (i + 1, i + 20) for i in range(1, 8)}
        rows.update({i: () for i in (8, *range(21, 28))})
        graph = pedigree(rows.items(), rows.copy())
        self.assertEqual(ancestry(graph, 1), {1, 2, 3, 4, 5, 21, 22, 23, 24})
        # Both cycles and dangling links beyond the walk still invalidate the load.
        for edge in ((1, 27), (7, 27)):
            bad = {**rows, 7: edge}
            self.assertRaises(CycleError, pedigree, bad.items(), bad.copy())
        for edge in ((8,), (8, 27, 3), (99, 27), (0, 27), (0xffffffff, 27),
                     (1 << 32, 27), (True, 27), (8.0, 27)):
            bad = {**rows, 7: edge}
            self.assertRaises(ValueError, pedigree, bad.items(), bad.copy())
        self.assertRaises(ValueError, pedigree, [*rows.items(), (8, ())], rows)
        self.assertRaises(ValueError, pedigree, rows.items(), {**rows, 7: ()})
        del rows[8]
        self.assertRaises(ValueError, pedigree, graph.items(), rows)


class Scope(NamedTuple):
    run: int = 42
    branch: int = 2
    epoch: int = 3
    proposal: int = 110
    revision: int = 6
    mode: str = "BilateralOffer"
    action: str = "commit"
    terms: tuple = ("union", "transfer")
    policy: int = 9
    first: int = 51
    first_gen: int = 9
    second: int = 54
    second_gen: int = 2
    armed_control: int = 80
    expires_control: int = 100


class Decision(NamedTuple):
    scope: Scope
    recipient: int
    slot: int
    sender: int
    modal: int
    sequence: int
    permission_epoch: int = 7
    received_control: int = 85
    origin: str = "HardwareNative"
    authenticated: bool = True
    confirmed: bool = True
    activated: bool = True


class Session(NamedTuple):
    # One source per active player, in a sparse roster. Modal IDs are private.
    bindings: tuple = ((51, 1, 71), (54, 3, 72))
    consumed: tuple = ((1, 3), (3, 4))
    outcomes: tuple = ()
    permission_epoch: int = 7

    def reset(self):
        if self.permission_epoch == (1 << 64) - 1:
            raise ValueError("permission epoch exhausted")
        return Session((), self.consumed, self.outcomes, self.permission_epoch + 1)


SCOPE = Scope()
LIVE = Session()
A = Decision(SCOPE, 51, 1, 1, 71, 4)
B = Decision(SCOPE, 54, 3, 3, 72, 5)


def word(n):
    return type(n) is int and 0 <= n < 1 << 64


def valid_scope(value):
    """Fixture clauses are labels or immutable (label, unsigned amount) pairs."""
    if (type(value) is not Scope or type(value.mode) is not str
            or value.mode not in ("BilateralOffer", "MultiClauseTreaty", "HierarchicalMandate")
            or type(value.action) is not str or value.action != "commit"
            or type(value.terms) is not tuple or not 1 <= len(value.terms) <= 4
            or not all(map(word, value[:5] + value[8:]))
            or value.first == value.second):
        return False
    for term in value.terms:
        if type(term) is str and term:
            continue
        if (type(term) is not tuple or len(term) != 2 or type(term[0]) is not str
                or not term[0] or not word(term[1])):
            return False
    return True


def valid_session(session):
    if (type(session) is not Session or not word(session.permission_epoch)
            or type(session.outcomes) is not tuple or not all(map(word, session.outcomes))):
        return False
    for rows, width, slot in ((session.bindings, 3, 1), (session.consumed, 2, 0)):
        if (type(rows) is not tuple or len(rows) > 4
                or any(type(r) is not tuple or len(r) != width or not all(map(word, r))
                       or r[slot] >= 4 for r in rows)):
            return False
    return True


def commit(session, scope, choices, *, now=90, eligible=(True, True), nonkin=True,
           capable=True, withdrawn=False, permitted=True, classified=True):
    """Serial reference for two distinct player endpoints. Inputs model confirmed facts."""
    if (len(eligible) != 2 or any(v is not True for v in (*eligible, nonkin, capable, permitted, classified))
            or withdrawn is not False or not word(now) or not valid_scope(scope)
            or not valid_session(session)
            or not scope.armed_control <= now < scope.expires_control
            or len(choices) != 2 or scope.proposal in session.outcomes):
        return None
    pending = {scope.first, scope.second}
    owners = {person: (slot, modal) for person, slot, modal in session.bindings}
    slots = {slot for _, slot, _ in session.bindings}
    used = dict(session.consumed)
    if (len(owners) != len(session.bindings) or len(slots) != len(session.bindings)
            or len(used) != len(session.consumed)):
        return None  # Ambiguous input cannot be repaired by dict overwrite.
    for d in choices:
        if (type(d) is not Decision or type(d.origin) is not str or d.origin != "HardwareNative"
                or d.authenticated is not True
                or d.confirmed is not True or d.activated is not True
                or not valid_scope(d.scope) or d.scope != scope
                or any(type(x) is not int for x in
                       (d.recipient, d.slot, d.sender, d.modal, d.sequence,
                        d.permission_epoch, d.received_control))
                or d.permission_epoch != session.permission_epoch
                or not scope.armed_control <= d.received_control <= now
                or d.recipient not in pending or d.slot != d.sender
                or owners.get(d.recipient) != (d.slot, d.modal)
                or d.slot not in used or not used[d.slot] < d.sequence < 2**64):
            return None
        pending.remove(d.recipient)
        used[d.slot] = d.sequence
    return session._replace(consumed=tuple(sorted(used.items())),
                            outcomes=session.outcomes + (scope.proposal,))


def clamp(*dials):
    return min((d if type(d) is int and d in (0, 1, 2) else 0 for d in dials), default=0)


class AuthorityTests(unittest.TestCase):
    def test_exact_clause_amounts_and_canonical_control_owners(self):
        scope = SCOPE._replace(terms=("union", ("payment", 1)))
        a, b = A._replace(scope=scope), B._replace(scope=scope)
        self.assertIsNotNone(commit(LIVE, scope, (a, b)))
        for terms in (("union", ("payment", True)), ("union", ("payment", 1.0)),
                      ("union", ["payment", 1]), list(scope.terms), ("union",)*5):
            wrong = scope._replace(terms=terms)
            self.assertIsNone(commit(LIVE, scope, (a, b._replace(scope=wrong))))
            self.assertIsNone(commit(LIVE, wrong, (a._replace(scope=wrong), b._replace(scope=wrong))))
        for slot in (-1, 4, True, 1.0):
            damaged = LIVE._replace(bindings=((51, slot, 71), LIVE.bindings[1]),
                                    consumed=((slot, 3), LIVE.consumed[1]))
            self.assertIsNone(commit(damaged, scope, (a._replace(slot=slot, sender=slot), b)))
        for bad in (scope._replace(armed_control=True), scope._replace(expires_control=1 << 64),
                    scope._replace(action="schedule")):
            self.assertIsNone(commit(LIVE, bad, (a._replace(scope=bad), b._replace(scope=bad))))
        self.assertEqual(LIVE.consumed, ((1, 3), (3, 4)))

    def test_seal_matrix_and_local_clamp(self):
        required = int(re.search(r"([\d,]+)-state adversarial matrix", SO)[1].replace(",", ""))
        count = accepted = 0
        for bits in product((False, True), repeat=12):
            (birth, mature, complete, disjoint, capable, owner, authenticated,
             generations, live, retained, permitted, classified) = bits
            b = B._replace(sender=3 if owner else 1, authenticated=authenticated,
                           scope=SCOPE if generations else SCOPE._replace(second_gen=1))
            result = commit(LIVE, SCOPE, (A, b), now=90 if live else 101,
                            eligible=(birth, mature), nonkin=complete and disjoint,
                            capable=capable, withdrawn=not retained,
                            permitted=permitted, classified=classified)
            self.assertEqual(result is not None, all(bits), bits)
            for viewer in range(3):
                count += 1
                accepted += int(result is not None)
                shown = clamp(viewer, 1, 2) if result else 0
                self.assertEqual(shown, min(viewer, 1) if all(bits) else 0)
        self.assertEqual((count, accepted), (required, 3))
        for dials in product((0, 1, 2, None), repeat=4):
            self.assertEqual(clamp(*dials), 0 if None in dials else min(dials))

    def test_shared_two_owner_gate(self):
        required = int(re.search(r"1\s*/\s*([\d,]+) gate", SL)[1].replace(",", ""))
        modes = ("BilateralOffer", "MultiClauseTreaty", "HierarchicalMandate")
        self.assertIn(" / ".join(modes), SL)
        origins = ("own", "wrong", "Stage", "Sim", "Wasm")
        # One shared predicate. Exercise each mode and vary the submitting owner.
        for mode, reverse in product(modes, (False, True)):
            scope = SCOPE._replace(mode=mode)
            left, right = (B, A) if reverse else (A, B)
            count = accepted = 0
            for origin, bits in product(origins, product((False, True), repeat=9)):
                a, b, nonkin, willing_a, willing_b, capable, current, exact, retained = bits
                choices = []
                if willing_a:
                    choices.append(left._replace(scope=scope))
                if willing_b:
                    offered = scope._replace(revision=6 if current else 5,
                                             action="commit" if exact else "schedule")
                    choices.append(right._replace(
                        scope=offered, sender=left.slot if origin == "wrong" else right.slot,
                        origin="HardwareNative" if origin in ("own", "wrong") else origin))
                result = commit(LIVE, scope, choices, eligible=(a, b), nonkin=nonkin,
                                capable=capable, withdrawn=not retained)
                count += 1
                accepted += int(result is not None)
                self.assertEqual(result is not None, all(bits) and origin == "own",
                                 (mode, reverse, origin, bits))
            self.assertEqual((count, accepted), (required, 1))

    def test_pending_decision_bound_to_current_terms_and_roles(self):
        for document in (GP, SC):
            self.assertRegex(document, r"B sees C and C sees B|C for B and B for C")
        self.assertEqual(commit(LIVE, SCOPE, (A, B)), commit(LIVE, SCOPE, (B, A)))
        for field, value in SCOPE._asdict().items():
            changed = value + 1 if type(value) is int else (
                value[:-1] if type(value) is tuple else value + "_other")
            stale = SCOPE._replace(**{field: changed})
            self.assertIsNone(commit(LIVE, SCOPE, (A, B._replace(scope=stale))), field)
        # An issuer cannot approve for either principal. Scheduling is not execution.
        mandate = SCOPE._replace(mode="HierarchicalMandate")
        invited = mandate._replace(action="schedule")
        a, b = A._replace(scope=mandate), B._replace(scope=mandate)
        self.assertIsNotNone(commit(LIVE, mandate, (a, b)))
        self.assertIsNone(commit(LIVE, mandate, (a._replace(scope=invited), b)))
        swapped = LIVE._replace(bindings=((51, 3, 71), (54, 1, 72)))
        self.assertIsNone(commit(swapped, mandate, (a, b)))
        issuer = b._replace(recipient=60, slot=0, sender=0, modal=73)
        session = Session(LIVE.bindings + ((60, 0, 73),), LIVE.consumed + ((0, 1),))
        for other in (a, b):
            self.assertIsNone(commit(session, mandate, (issuer, other)))

    def test_no_partial_consumption_on_malformed_or_revoked_pair(self):
        for bad in (None, A._replace(sequence=5), B._replace(recipient=51),
                    B._replace(scope=SCOPE._replace(second_gen=2.0)),
                    B._replace(sender=1), B._replace(slot=4, sender=4),
                    B._replace(activated=False), B._replace(authenticated=False),
                    B._replace(confirmed=False), B._replace(modal=A.modal),
                    B._replace(origin="NPC"), B._replace(origin="RuleIr"),
                    B._replace(sequence=4), B._replace(sequence=5.0),
                    B._replace(slot=3.0), B._replace(authenticated=1)):
            for choices in ((A, bad), (bad, A)):
                self.assertIsNone(commit(LIVE, SCOPE, choices), bad)
        for choices in ((), (A,), (A, A, B)):
            self.assertIsNone(commit(LIVE, SCOPE, choices))
        self.assertIsNone(commit(LIVE, SCOPE, (A, B), withdrawn=True))
        self.assertIsNone(commit(LIVE, SCOPE, (A, B), capable=False))
        self.assertEqual(commit(LIVE, SCOPE, (A, B)).consumed, ((1, 4), (3, 5)))

    def test_one_slot_cannot_approve_for_both_players(self):
        shared = LIVE._replace(bindings=((51, 1, 71), (54, 1, 72)))
        for first, second in ((A, B), (B, A)):
            choices = (first._replace(slot=1, sender=1, sequence=4),
                       second._replace(slot=1, sender=1, sequence=5))
            self.assertIsNone(commit(shared, SCOPE, choices))

    def test_fresh_serial_cannot_reopen_a_settled_proposal(self):
        newer = A._replace(sequence=5), B._replace(sequence=6)
        done = commit(LIVE, SCOPE, (A, B))
        self.assertIsNone(commit(done, SCOPE, newer))
        for session in (LIVE._replace(bindings=((51, 2, 70),) + LIVE.bindings),
                        LIVE._replace(consumed=((1, 10),) + LIVE.consumed)):
            self.assertIsNone(commit(session, SCOPE, (A, B)))
        for invalid in (dict(eligible=()), dict(eligible=(True,)), dict(eligible=(True, 1)),
                        dict(withdrawn=None), dict(permitted=1), dict(now=90.0)):
            self.assertIsNone(commit(LIVE, SCOPE, (A, B), **invalid))
        self.assertIsNone(commit(LIVE, SCOPE, (A, B._replace(sequence=2**64))))
        for invalid in (True, 1.0, -1, 3):
            self.assertEqual(clamp(invalid, 2, 2), 0)

    def test_agreed_control_window_on_receipt_and_use(self):
        self.assertIn("[armed_control, expires_control)", NW)
        for received, used in product((79, 80, 99, 100), repeat=2):
            choices = tuple(d._replace(received_control=received) for d in (A, B))
            result = commit(LIVE, SCOPE, choices, now=used)
            self.assertEqual(result is not None, 80 <= received <= used < 100)
        for early in ((A._replace(received_control=79), B), (A, B._replace(received_control=79))):
            self.assertIsNone(commit(LIVE, SCOPE, early))

    def test_permission_reset_preserves_outcomes_without_reauthorizing(self):
        self.assertIn("permission_epoch:u64", NW)
        self.assertRaises(ValueError, LIVE._replace(permission_epoch=(1 << 64) - 1).reset)
        committed = commit(LIVE, SCOPE, (A, B))
        self.assertIsNone(commit(committed, SCOPE, (A, B)))
        future = SCOPE._replace(proposal=111)
        a = A._replace(scope=future, sequence=5)
        b = B._replace(scope=future, sequence=6)
        self.assertIsNotNone(commit(committed, future, (a, b)))
        # Reuse the same numeric serials *across* namespaces to isolate the epoch check.
        checkpoint = committed.reset()
        self.assertEqual(checkpoint.bindings, ())
        self.assertEqual(checkpoint.permission_epoch, 8)
        restored = checkpoint._replace(bindings=LIVE.bindings)
        fresh_a, fresh_b = a._replace(permission_epoch=8), b._replace(permission_epoch=8)
        for pair in ((a, b), (a, fresh_b), (fresh_a, b),
                     (fresh_a._replace(sequence=4), fresh_b),
                     (fresh_a, fresh_b._replace(sequence=5))):
            self.assertIsNone(commit(restored, future, pair))
        after = commit(restored, future, (fresh_a, fresh_b))
        self.assertEqual(after.outcomes, (110, 111))
        self.assertEqual(after.consumed, ((1, 5), (3, 6)))


if __name__ == "__main__":
    unittest.main()
