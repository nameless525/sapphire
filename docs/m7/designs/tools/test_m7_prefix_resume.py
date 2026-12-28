"""Separate S108 hypothesis. Keep two actual results with their original debits.

The old journal lacks these attestations and still restarts at zero. This
projection assumes both peers already fund verification, exact retained bytes
and pins, plus the same underlying withdrawal and freeze implementations.
An additional dispatch for any of that work consumes additional WU.
"""
from dataclasses import replace
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_locked_recovery as j, test_m7_locked_service as service
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_locked_recovery as j, test_m7_locked_service as service


eco, owners = service.eco, service.owners
TOTAL = Struct("<4i")
ROWS = tuple(service.rows())
ROUTES = ((9, 128, 129, 5 * eco.Q),)
# Preserve all native cells, including the 246 without a detailed extension.
cells = {h.key: h.save()[0] for h in ROWS}
NATIVE = b"".join(TOTAL.pack(*cells.get(i, (i, 0, 0, 0))) for i in range(256))
DETAIL = tuple((h.key, h.save()[1]) for h in ROWS)
# A separate viewer authorization for the seam observation. The historical
# grant in the D40 replay still expires only at PermissionReset.
REQUEST = (3, 12, 19, "seam")
RIGHTS = (REQUEST, (3, 12, 20, "footing"))
OPENING = (REQUEST, RIGHTS, NATIVE, DETAIL, ROUTES)
WITHDRAWN = (RIGHTS[1:], ("seam",), (3, 12, 19))
# The requested five units are below the opening eight. Use an independent
# expected pin for this fixed source, never a second execution on validation.
FROZEN = (NATIVE, DETAIL, ((9, 128, 129, 327680),))
EXTRA = (("ordinary sale", 0), ("ordinary assessment", 0))


def revoke(opening):
    request, grants = opening[:2]
    if grants.count(request) != 1:
        raise ValueError("no unique grant")
    return tuple(g for g in grants if g != request), (request[-1],), request[:3]


def restore_rows(native, detail):
    return tuple(eco.restore(k, TOTAL.unpack_from(native, k * TOTAL.size), saved, clock=(0, 100))
                 for k, saved in detail)


def freeze(opening):
    native, detail, routes = opening[2:]
    published = {h.key: h for h in restore_rows(native, detail)}
    return native, detail, eco.pin_routes(published, routes, True)


class Operation(NamedTuple):
    owner: str
    revision: int
    cost: int
    inputs: tuple
    output: tuple


# Signed fixture projections. Bind the implementation, inputs, observable
# outputs and cost on both sides independently of the task display names.
OPERATIONS = (Operation("SO1.withdraw", 1, 1, OPENING[:2], WITHDRAWN),
              Operation("BS1.freeze", 3, 1, OPENING[2:], FROZEN))
KERNELS = (revoke, freeze)
EPOCH = j.IMAGE.epoch
SOURCES = (j.Seal(), j.DESKTOP)
_SIGNED = OPERATIONS, KERNELS, EPOCH, SOURCES, EXTRA


def original():
    """Check the actual input order even when reordered rights revoke identically."""
    return (j.current_contract() and j.exact((OPERATIONS, KERNELS, EPOCH, SOURCES, EXTRA), _SIGNED)
            and j.exact(OPENING, OPERATIONS[0].inputs + OPERATIONS[1].inputs)
            and j.exact(KERNELS, (revoke, freeze)))


def attestation(seal, care):
    return tuple((slot, seal, EPOCH, care, "unlinked", "ORD1/bloom-1", OPERATIONS)
                 for slot, _ in seal.peers)


# These additional grants are separate from the original ORD1 approvals.
CERTIFIED = tuple(attestation(s, care) for s in SOURCES for care in (False, True))


def replacement(seal):
    approvals = j.APPROVED[SOURCES.index(seal)]
    readers = tuple(j.locked.Direct(j.IMAGE, j.CONTENT) for _ in seal.peers)
    return j.Switch(approvals, readers)


def bind_visits(seal, names):
    """Resolve the synthetic owner templates in the incident's actual realm."""
    _, world, realm, generation = seal.generation
    _, second, due, _ = seal.appointment
    registry = {v.item: v for v in j.OWNER_TEMPLATES}
    visits = []
    for name in names:
        if name not in registry:
            continue
        v = registry[name]
        route = v.route._replace(world=world, realm=realm, generation=generation,
                                 step=due, instant=(second, 0, 1))
        visits.append((v._replace(route=route),))
    return tuple(visits)


def with_care(order):
    i = order.index(("care", 0)) + 1
    return order[:i] + EXTRA + order[i:]


class Compatible(j.Incident):
    """One writer for both branches. The switch never starts a new incident."""

    def __init__(self, seal=j.Seal(), *, prior=2, care=False, service_cut=j.limits.FUNDED):
        # prior includes the exact accepted prefix and any invalidated lookup
        # work. Import at most the first 22 legacy dispatches for this fixture.
        j.locked.integer(prior, 0, 22)
        if type(care) is not bool:
            raise ValueError("unknown service branch")
        if (not original() or not any(j.exact(seal, approved) for approved in SOURCES)
                or not j.matches_source(seal) or not j.exact(j.IMAGE.epoch, EPOCH)):
            raise ValueError("uncertified source at original dispatch")
        self.care = care
        self.source = OPENING
        self.calls = []
        super().__init__(seal, reader=None, tariff=None, service=service_cut)
        if care:
            self.roots = tuple((slot, s, pre._replace(witnesses=with_care(pre.witnesses)),
                                post._replace(witnesses=with_care(post.witnesses)))
                               for slot, s, pre, post in self.roots)
        # Reconstruct the original paid trace, before the projected overrun.
        for i in range(prior):
            self.spent += 1
            self.private += (self._dispatch(i),)
        self._pin = self._progress()

    def _progress(self):
        return super()._progress() + (self.care, self.source)

    def _plan(self, tariff, reader, boundaries):
        tasks = j.plan(tariff, reader, boundaries)
        if not self.care:
            return tasks
        i = tasks.index((("care", 0),)) + 1
        return tasks[:i] + tuple((item,) for item in EXTRA) + tasks[i:]

    def receipt(self, i):
        if i >= len(OPERATIONS):
            return super().receipt(i)
        return self.seal, (OPERATIONS[i], EPOCH, self._service, self.care), i, self.tasks[i]

    def _dispatch(self, i):
        self.calls.append(self.tasks[i])
        expected = self.receipt(i)
        if i < len(OPERATIONS):
            # Keep the actual output, not a manufactured successor receipt.
            output = KERNELS[i](self.source)
            op = OPERATIONS[i]._replace(output=output)
            actual = self.seal, (op, EPOCH, self._service, self.care), i, self.tasks[i]
            if not j.exact(actual, expected):
                raise ValueError("noncanonical prefix")
            return actual
        if self.tasks[i][0][0] == "lookup":
            # An old name walk beyond the common prefix remains spent even
            # though a verified ORD1 lease removes it from the replacement.
            j.locked.pressure.read(j.IMAGE, None, self.tasks[i][0][1])
        return expected

    def _switch_prefix(self, tasks):
        # Old index two is lookup[0], new index two services native rows.
        # Nothing following this boundary is eligible, even on a name match.
        return min(len(OPERATIONS), len(self.private))

    def _eligible(self, evidence):
        return (original() and any(j.exact(evidence, record) for record in CERTIFIED)
                and j.exact(evidence, attestation(self.seal, self.care))
                and j.exact(self.source, OPENING)
                and j.exact(EPOCH, getattr(j.IMAGE, "epoch", None)))

    def projection(self, permit, approval=None):
        """Offline check of selected suffix values against the scalar reference."""
        if (self.installed is None or not j.exact(self._progress(), self._pin)
                or not j.qualified(self.seal, self.switch)
                or self.reader is not self.switch.readers[0] or not j.exact(self.tariff, j.TARIFF)
                or not j.exact(self.tasks, tuple(r[-1] for r in self.private))):
            raise ValueError("unpublished")
        withdrawal, frozen = (r[1][0].output for r in self.private[:2])
        native, detail, pins = frozen
        _, prep, fold = j.locked.collision(j.IMAGE, self.reader, self.tariff,
                                           pre_cuts=0, fold_cuts=0, extra=0, guard=1)
        grown = service.kernel.bloom(restore_rows(native, detail), (prep, fold))
        world = service.settlement(pins, grown, permit)
        groups = bind_visits(self.seal, (n for n, _ in self.installed.witnesses))
        log = owners.trace(groups, withdrawal[1])
        primary = owners.primary(groups, withdrawal[1])
        care = owners.ordinary(primary, approval, assessed="Ben", funded=self.care)
        return world, {v.item: result for v, result, *_ in log}, care


class PrefixResume(unittest.TestCase):
    def test_rights_order_is_input_even_when_the_same_grant_survives(self):
        seal = j.Seal()
        hold = Compatible(seal, care=True)
        changed = (REQUEST, RIGHTS[::-1], *OPENING[2:])
        self.assertEqual(revoke(changed), WITHDRAWN)
        with patch.object(sys.modules[__name__], "OPENING", changed):
            self.assertRaises(ValueError, Compatible, seal, care=True)
            self.assertFalse(hold.resume(evidence=attestation(seal, True), switch=replacement(seal)))
        self.assertEqual((hold.spent, hold.installed, hold.switch), (2, None, None))

    def test_original_source_and_selected_implementation_cannot_be_relabelled(self):
        seal = j.Seal()
        for edit in (dict(world=2), dict(generation=5), dict(epoch=EPOCH+1),
                     dict(data=b"\x01" + j.IMAGE.data[1:])):
            with patch.object(j, "IMAGE", replace(j.IMAGE, **edit)):
                with self.assertRaisesRegex(ValueError, "uncertified source"):
                    Compatible(care=True)
        hold = Compatible(care=True)
        self.assertTrue(hold.resume(evidence=attestation(seal, True), switch=replacement(seal)))
        for reader, tariff in ((None, None), (hold.reader, None), (j.READER, j.TARIFF)):
            with patch.object(hold, "reader", reader), patch.object(hold, "tariff", tariff):
                with self.assertRaisesRegex(ValueError, "unpublished"):
                    hold.projection(True)
        self.assertTrue(hold.projection(True)[0])

    def test_failed_reissued_operation_remains_charged_and_retryable(self):
        seal = j.Seal()
        for care in (True, False):
            hold = Compatible(prior=1, care=care)
            proof = attestation(seal, care)
            with patch.object(eco, "pin_routes", return_value=()):
                self.assertFalse(hold.resume(evidence=proof, switch=replacement(seal)))
            self.assertEqual((hold.spent, len(hold.private), hold.drain()), (2, 1, ()))
            self.assertEqual(hold.resume(evidence=proof), not care)
            self.assertEqual(hold.spent, 2 if care else 47)

    def test_base_entry_requires_evidence_and_post_install_uses_frozen_owners(self):
        seal = j.Seal()
        hold = Compatible(care=True)
        change = replacement(seal)
        proof = attestation(seal, True)
        self.assertFalse(j.Incident.resume(hold, switch=change))
        with patch.dict(owners.REGISTRY, {"P0": owners.REGISTRY["Ben"]}):
            self.assertFalse(hold.resume(evidence=proof, switch=change))
        self.assertEqual((hold.spent, hold.switch), (2, None))
        self.assertTrue(hold.resume(evidence=proof, switch=change))
        baseline = hold.projection(True)
        with patch.dict(owners.REGISTRY, {"footing": owners.REGISTRY["seam"],
                                         "P0": owners.REGISTRY["Ben"]}):
            self.assertEqual(hold.projection(True), baseline)

    def test_physical_limits_with_and_without_new_care(self):
        for seal, cap in zip(SOURCES, (48, 56)):
            change = replacement(seal)
            for care in (False, True):
                proof = attestation(seal, care)
                cost = 46 + 2 * int(care)
                for prior in range(cap - cost + 4):
                    hold = Compatible(seal, prior=prior, care=care)
                    original = hold.private
                    retained = min(prior, 2)
                    total = prior + cost - retained
                    with self.subTest(cap=cap, care=care, prior=prior):
                        self.assertEqual(hold.resume(evidence=proof, switch=change), total <= cap)
                        if total > cap:
                            self.assertEqual((hold.spent, hold.private, hold.switch),
                                             (prior, original, None))
                            self.assertEqual(hold.drain(), ())
                            continue
                        self.assertEqual(len(hold.tasks), cost)
                        self.assertEqual((hold.spent, len(hold.calls)), (total, total))
                        self.assertEqual(hold.calls[prior:], list(hold.tasks[retained:]))
                        for i in range(retained):
                            self.assertIs(hold.private[i], original[i])
                        self.assertEqual(hold.installed.calendar, (100, 13))
                        self.assertEqual(hold.installed.clock.steps, j.DUE)
                        self.assertFalse(hold.resume(evidence=proof, switch=change))
                        self.assertEqual(hold.spent, total)
            # Legacy evidence alone still grants no cross-implementation credit.
            legacy = j.Incident(seal, reader=None, tariff=None, paid=cap-45, retained=2)
            self.assertFalse(legacy.resume(switch=change))

    def test_material_results_are_consumed_once_across_both_route_verdicts(self):
        seal = j.Seal()
        hold = Compatible(care=True)
        proof = attestation(seal, True)
        expected = tuple(eco.sweep(h, True) for h in ROWS)
        initial = owners.primary(bind_visits(seal, (v.item for v in owners.LOCKED)), ("seam",))
        stale = owners.primary(((v,) for v in owners.LOCKED), ("seam",))
        self.assertNotEqual(initial.offer.scope, stale.offer.scope)
        self.assertEqual((len(NATIVE), sum(len(d) for _, d in DETAIL)), (4096, 640))
        # The two operations really ran on the original branch. A second
        # freeze would invoke the independent route planner again.
        with patch.object(eco, "pin_routes", side_effect=AssertionError("re-froze")):
            self.assertTrue(hold.resume(evidence=proof, switch=replacement(seal)))
            for permit in (False, True):
                world, results, (paid, receipt) = hold.projection(permit, initial.offer)
                self.assertEqual(world, service.settlement(ROUTES, expected, permit))
                self.assertEqual(world[1], {9: 2 * eco.Q if permit else 0})
                self.assertIsNone(results["seam"])
                self.assertFalse(results["footing"])
                self.assertEqual((receipt.paid, paid.clinic.earnings, paid.clinic.dressings), (4, 7, 0))
                self.assertEqual([t.buyer for t in paid.recovering], ["Ada", "Ben"])
                self.assertEqual(hold.projection(permit, None)[2], (initial, None))
                self.assertEqual(hold.projection(permit, stale.offer)[2], (initial, None))
        self.assertEqual((len(hold.calls), hold.spent), (48, 48))
        before = hold.delivered
        for old, owed in zip(before, hold.drain()):
            self.assertEqual(old + owed, hold.installed.effects)
        self.assertEqual(hold.drain(), ((), ()))

    def test_stale_proofs_and_crossed_results_invalidate_reuse(self):
        seal = j.Seal()
        hold = Compatible(prior=4)
        change = replacement(seal)
        proof = attestation(seal, False)
        paid = hold.spent, hold.private
        p0, frozen = OPERATIONS
        wrong = (p0._replace(revision=2), p0._replace(cost=True),
                 p0._replace(inputs=(REQUEST, RIGHTS[::-1])), p0._replace(output=(RIGHTS, (), ())))
        mutations = [(op, frozen) for op in wrong]
        mutations += [(p0, frozen._replace(output=value)) for value in (
            (NATIVE[:-1], DETAIL, ROUTES), (NATIVE, DETAIL[::-1], ROUTES),
            (NATIVE, DETAIL, ((9, 128, 130, 5 * eco.Q),)))]
        for altered in (None, proof[:1], proof[::-1], (proof[0], proof[0]),
                        attestation(j.DESKTOP, False), attestation(seal, True),
                        *((proof[0], proof[1][:-1] + (ops,)) for ops in mutations)):
            self.assertFalse(hold.resume(switch=change, evidence=altered))
        with patch.object(j, "IMAGE", replace(j.IMAGE, epoch=EPOCH+1)):
            self.assertFalse(hold.resume(switch=replacement(seal), evidence=proof))
        with patch.object(j, "IMAGE", replace(j.IMAGE, world=j.IMAGE.world+1)):
            self.assertFalse(hold.resume(switch=replacement(seal), evidence=proof))
        with patch.object(hold, "source", (REQUEST, RIGHTS, NATIVE, DETAIL[::-1], ROUTES)):
            self.assertFalse(hold.resume(switch=change, evidence=proof))
        for invalid in (hold.private[::-1], hold.private[1:], hold.private[:1]*4):
            self.assertFalse(hold.resume(switch=change, evidence=proof, saved=(4, invalid)))
        self.assertFalse(hold.resume(switch=change, evidence=proof, spool=3))
        self.assertEqual((hold.spent, hold.private), paid)
        self.assertTrue(hold.resume(switch=change, evidence=proof))

    def test_retry_after_loss_or_failure_cannot_claim_another_credit(self):
        seal = j.Seal()
        proof = attestation(seal, False)
        change = replacement(seal)
        hold = Compatible(prior=2)
        self.assertFalse(hold.resume(evidence=proof, switch=change, stop=2))
        self.assertEqual(hold.spent, 2)
        old = hold.private
        hold.discard_suffix(1)
        self.assertFalse(hold.resume(evidence=proof, saved=(2, old)))
        self.assertFalse(hold.resume(evidence=proof, switch=change))
        self.assertFalse(hold.resume(evidence=proof, stop=2, abort=True))
        self.assertEqual((hold.spent, len(hold.private)), (4, 2))
        self.assertTrue(hold.resume(evidence=proof))
        self.assertEqual(hold.spent, 48)
        self.assertEqual(hold.calls.count((("freeze", 0),)), 2)
        self.assertEqual(hold.calls.count((("P0", 0),)), 1)
        # With the care reserve even one invalidation leaves the cut blocked.
        hold = Compatible(care=True)
        hold.discard_suffix(1)
        self.assertFalse(hold.resume(evidence=attestation(seal, True), switch=change))
        self.assertEqual((hold.spent, len(hold.private), hold.switch), (2, 1, None))

    def test_independent_service_gate_and_confirmed_retries(self):
        seal = j.Seal()
        proof = attestation(seal, True)
        change = replacement(seal)
        busy = j.limits.FUNDED._replace(other=j.limits.Load(33, 0, 0))
        blocked = Compatible(care=True, service_cut=busy)
        self.assertFalse(blocked.resume(evidence=proof, switch=change))
        self.assertEqual(blocked.spent, 2)
        hold = Compatible(care=True)
        self.assertFalse(hold.resume(evidence=proof, switch=change, roots=()))
        self.assertEqual((hold.spent, len(hold.private), hold.drain()), (48, 48, ()))
        self.assertFalse(hold.resume(evidence=proof[:1]))
        self.assertFalse(hold.resume(evidence=proof, switch=change))
        self.assertTrue(hold.resume(evidence=proof))
        self.assertEqual((hold.spent, len(hold.calls)), (48, 48))


if __name__ == "__main__":
    unittest.main()
