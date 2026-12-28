"""M7-only planning checks. Run python3 -ISB designs/tools/test_m7_valley_event.py."""
from collections import Counter
from dataclasses import fields, replace
from itertools import product
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import valley as v
    from .valley import contracts, courier, event, market
    from .valley import routes as compiled
    from .valley.fixtures import routes, trade
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import valley as v
    from valley import contracts, courier, event, market
    from valley import routes as compiled
    from valley.fixtures import routes, trade


class ValleyEvent(unittest.TestCase):
    def test_all_histories_match_independent_paths_and_closed_form(self):
        self.assertEqual(v.FACTORS, ("restock", "flood", "permit", "delivered", "previous_short",
                                     "vote", "staff", "materials", "split", "last_day"))
        edges, modes, stocks, complete = Counter(), Counter(), Counter(), []
        for i in range(1024):
            s = v.variant(i)
            fast = v.simulate(s)
            scalar = v.simulate(s, reference=True)
            self.assertEqual(fast.checkpoint(), scalar.checkpoint(), i)
            state = fast.state
            grain = state.agreement.grain
            edge = 7 if s.restock and s.permit else 0 if s.flood else 9
            lit = bool(edge)
            workshop = not lit and s.previous_short and s.vote and s.staff and s.materials == 2
            freight = (lit and s.delivered) or workshop
            paid = freight and s.last_day < 10
            stock = (s.split[0], s.split[1] - int(not paid)) if freight else (2, 0)
            self.assertEqual((state.market.first_edge, state.ferry.boarded(24),
                              bool(state.acknowledgement), bool(state.society.opened_on)),
                             (edge, lit, lit and s.delivered, workshop), i)
            self.assertEqual((grain.stock, grain.source, grain.awards, grain.state),
                             (stock, 6 - sum(stock), int(paid), "complete" if paid else "shortfall"), i)
            self.assertEqual(state.society.paid, 6 * workshop, i)
            self.assertEqual(grain.opening_ticket, grain.tickets[1], i)
            edges[state.market.first_edge] += 1
            modes[state.mode] += 1
            stocks[grain.stock] += 1
            complete.append(grain.awards)
        self.assertEqual(edges, {0: 384, 7: 256, 9: 384})
        self.assertEqual(modes, dict(none=680, courier=320, workshop=24))
        self.assertEqual(stocks, {(2, 0): 680, (3, 2): 86, (4, 1): 86, (3, 3): 86, (4, 2): 86})
        # Removing a flood need not preserve a workshop that it helped trigger.
        flood_effect = Counter(complete[i | 2] - complete[i] for i in range(1024) if not i & 2)
        self.assertEqual(flood_effect, {-1: 90, 0: 416, 1: 6})

    def test_exact_queue_and_only_one_pool_served(self):
        roster = routes.bookings().projection
        self.assertEqual((len(roster.runs), sum(r.size for r in roster.runs)), (100, 100_000))
        for lit, cancelled in product((False, True), repeat=2):
            fast, rows = courier.depart(cancelled, lit, reference=False)
            scalar, individuals = courier.depart(cancelled, lit, reference=True)
            self.assertEqual(fast, scalar)
            expected = [i for i in range(1, 129) if not (i == 23 and cancelled)][:23 if lit else 0]
            self.assertEqual([i for i in range(1, 129) if fast.boarded(i)], expected)
            self.assertEqual((individuals, rows), (128, 6 if cancelled else 7))
            paid = courier.world._Occurrence.restore(fast.checkpoint)
            self.assertEqual(paid.charges, {1: rows + 1})
            self.assertEqual([r for r in paid.projection.by_id if r.venue != 1], roster.by_id[1:])
            self.assertEqual(paid.projection.cursor, roster.cursor)
            self.assertEqual([paid.projection.riders[c].ticket for c in (23, 24, 25)],
                             [2**32 - 1, 2**32, 2**32 + 1])
            with self.assertRaisesRegex(ValueError, "already served"):
                paid.publish(23)
            if lit:
                # Preserve the population count while assigning the final
                # seat to #25 over #23 or #24.
                forged = (fast.mask ^ (1 << (fast.mask.bit_length() - 1))) | (1 << 24)
                with self.assertRaisesRegex(ValueError, "out-of-order"):
                    replace(fast, mask=forged)

    def test_compiled_witness_is_rechecked_before_any_debit(self):
        opening = routes.district()
        policy = compiled.Policy(world=1, epoch=1, grants=1, endpoints=1, profile=1, clock=1)
        family = compiled.compile_routes(opening.roads, tuple(s.node for s in opening.sellers),
                                         (1, 3), policy)
        for restock, permit, flood, stale in product((False, True), repeat=4):
            s = v.scenario(restock=restock, permit=permit, flood=flood, stale=stale)
            probed = v.simulate(s, families=family, policy=policy)
            self.assertEqual(probed.checkpoint(), v.simulate(s, reference=True).checkpoint())
        # A family for a different run is ineligible even if all roads match.
        foreign = v.scenario(run=2)
        with patch.object(compiled, "rank", side_effect=AssertionError("foreign probe")):
            self.assertEqual(v.simulate(foreign, families=family, policy=policy), v.simulate(foreign))
        runner = v.start(families=family, policy=policy)
        previous = runner.advance(2)
        real = compiled.rank(family, opening._replace(closed=frozenset({1}), now=2, dusk=4), policy)
        # An overstated cost once bypassed the handoff check by causing an
        # early refusal, which in turn let the council spend six coins.
        for row in ((1, 2, 9, 8), (2, 2, 9, 8), (True, 2, 7, 8),
                    (1, 2.0, 7, 8), (1, 2, 7.0, 8), (1, 2, 7, 8.0)):
            with self.subTest(row=row), patch.object(compiled, "rank", return_value=real._replace(rows=(row,))):
                with self.assertRaisesRegex(ValueError, "changed supply cut"):
                    runner.advance(10)
                self.assertIs(runner.result(), previous)
        with patch.object(compiled, "rank", return_value=real._replace(rows=())):
            with self.assertRaisesRegex(ValueError, "unverified shortage"):
                runner.advance(10)
        self.assertIs(runner.result(), previous)
        self.assertEqual(runner.advance(10).checkpoint(), v.simulate().checkpoint())

        # Even a refusal needs a fresh supply check. Do not double-charge
        # the same recheck when a purchase actually settles.
        for options in ({}, dict(stale=True), dict(approved=False), dict(oil_at=2), dict(oil_at=4)):
            with patch.object(routes, "solve", wraps=routes.solve) as owner:
                actual = v.simulate(v.scenario(**options), families=family, policy=policy)
                self.assertEqual(owner.call_count, 1)
                self.assertEqual(actual.work.arc_reads, 7 + real.witness_reads)
            self.assertEqual(actual.checkpoint(), v.simulate(v.scenario(**options), reference=True).checkpoint())

    def test_wrong_order_or_missing_attempt_cannot_publish(self):
        split = courier.Letter(1, (3, 3))
        other = courier.Letter(1, (4, 2), branch=7)
        tied = courier.Acknowledgement(courier.Letter(1, (4, 2)), 5)
        for owner, method, value, until, reason in (
                (courier, "dispatch", split, 3, "unmatched dispatch"),
                (courier, "dispatch", None, 3, "unmatched dispatch"),
                (courier, "acknowledge", courier.Acknowledgement(other, 4), 4, "unmatched acknowledgement"),
                (courier, "acknowledge", tied, 4, "unmatched acknowledgement"),
                (event, "proposal", None, 10, "freight proposal")):
            for reference in (False, True):
                runner = v.start(v.scenario(last_day=10), reference=reference)
                before = runner.advance(until - 1)
                with patch.object(owner, method, return_value=value):
                    with self.assertRaisesRegex(ValueError, reason):
                        runner.advance(until)
                self.assertIs(runner.result(), before)
                self.assertEqual(runner.advance(10).state.agreement.grain.stock, (4, 1))
        runner = v.start(v.scenario(restock=False, staff=False))
        before = runner.advance(4)
        with patch.object(event, "_service", return_value="workshop"):
            with self.assertRaisesRegex(ValueError, "unfunded freight mode"):
                runner.advance(6)
        self.assertIs(runner.result(), before)

    def test_oil_and_crew_posts_are_independent(self):
        for options, reason in ((dict(approved=False), "declined"),
                                (dict(stale=True), "stale route approval"),
                                (dict(oil_at=2), "arrival before travel was possible"),
                                (dict(oil_at=4), "missed dusk"), (dict(oil_at=5), "missed dusk"),
                                (dict(dry=False), "no route before dusk")):
            s = v.scenario(**options)
            result = v.simulate(s)
            self.assertEqual(result.checkpoint(), v.simulate(s, reference=True).checkpoint())
            oil = result.state.market
            self.assertEqual((oil.reason, oil.ledger.stock, oil.ledger.window), (reason, 1, ()))
            self.assertEqual(dict(oil.ledger.balances)[90], 100)
            self.assertEqual((result.state.ferry.seats, result.state.ferry.wages), (0, 1))
        actual = v.simulate()
        oil = actual.state.market
        receipt, = oil.ledger.window
        self.assertEqual((receipt.goods, receipt.fee, dict(oil.ledger.balances)[90]), (4, 0, 96))
        self.assertEqual(trade.decide(trade.restart(oil.ledger), receipt.command, 5, (90,)),
                         (oil.ledger, receipt))
        self.assertEqual((actual.state.ferry.seats, actual.state.ferry.wages), (23, 2))
        old = v.simulate(v.scenario(stale=True)).state.market
        self.assertEqual((old.closed, old.first_edge), (oil.closed, oil.first_edge))
        self.assertEqual((oil.topology, old.topology), (1, 3))

    def test_correct_ticket_is_necessary_but_insufficient(self):
        for changes in (dict(cancelled=False), dict(arrived=False), dict(delivered=False),
                        dict(acknowledged_at=5)):
            result = v.simulate(v.scenario(**changes))
            state = result.state
            self.assertEqual(state.ferry.seats, 23)
            self.assertIsNone(state.acknowledgement)
            self.assertEqual(bool(state.arrival), "cancelled" not in changes and "arrived" not in changes)
            self.assertEqual(state.agreement.grain.stock, (2, 0))
            self.assertFalse(state.society.opened_on)
        landing = v.simulate().state.arrival
        sent = landing.letter
        ack = courier.Acknowledgement(sent, 4)
        self.assertIs(courier.acknowledge(landing, ack, ack), ack)
        self.assertIsNone(courier.acknowledge(landing, replace(ack, day=5)))
        with self.assertRaises(ValueError):
            courier.acknowledge(landing, replace(ack, day=5), ack)
        for changed in (None, sent, replace(landing, letter=replace(sent, run=2)),
                        replace(landing, letter=replace(sent, branch=2)),
                        replace(landing, letter=replace(sent, split=(3, 3)))):
            with self.assertRaisesRegex(ValueError, "unmatched letter"):
                courier.acknowledge(changed, ack)
        for bad in (dict(ticket=0), dict(ticket=float(2**32)), dict(recipient=24),
                    dict(venue=True), dict(citizen=23), dict(expires=6), dict(day=2)):
            with self.assertRaises(ValueError):
                replace(sent, **bad)

    def test_earned_work_and_future_slot_are_distinct(self):
        s = v.scenario(restock=False)
        runner = v.start(s)
        hearing = runner.advance(4).state
        self.assertEqual((hearing.society.funds, hearing.society.held, hearing.society.paid), (6, 6, 0))
        installed = runner.advance(5).state
        self.assertEqual((installed.society.paid, installed.society.materials), (6, 0))
        self.assertEqual(installed.agreement.grain.source, 4)
        self.assertEqual(runner.advance(6).state.agreement.grain.source, 3)
        self.assertEqual(runner.advance(10).state.agreement.grain.awards, 1)
        for edit in (dict(willing=3), dict(readbacks=0), dict(clerk=False), dict(meeting=False),
                     dict(land=False), dict(vote=False), dict(staff=False), dict(ridge=False),
                     dict(available=6), dict(opposed=7), dict(walkable=False), dict(funds=5),
                     dict(previous_short=False), dict(materials=1)):
            failed = v.simulate(replace(s, **edit)).state
            self.assertEqual((failed.society.paid, failed.society.held, failed.agreement.grain.source),
                             (0, 0, 4), edit)
        by_card = v.simulate(replace(s, clerk=False, card=True)).state
        self.assertEqual((by_card.mode, by_card.agreement.grain.awards), ("workshop", 1))
        by_porter = v.simulate(replace(s, vote=False, alternate=True)).state
        self.assertEqual((by_porter.mode, by_porter.society.paid, by_porter.agreement.grain.awards),
                         ("porter", 0, 1))
        repair = v.simulate(replace(s, split_customs=True)).state
        self.assertEqual((repair.society.paid, repair.society.samples, repair.agreement.grain.source),
                         (6, 1, 1))

    def test_prepaid_porter_earns_standby_once_and_refunds_the_missed_date(self):
        for missing, last_day in product((True, False), (9, 10)):
            s = v.scenario(alternate=True, delivered=not missing, last_day=last_day)
            runner = v.start(s)
            self.assertIsNone(runner.advance(1).state.porter)
            booked = runner.advance(2).state.porter
            self.assertEqual((booked.held, booked.paid, booked.player), (4, 0, 0))
            with self.assertRaises(ValueError):
                booked.close(s, 8)
            for date in range(3, 11):
                step = runner.advance(date)
                purse = step.state.porter
                self.assertEqual(purse.held + purse.paid + purse.player, 4)
                self.assertEqual(purse.close(s, date), purse)
                runner.restore(step.checkpoint())
            self.assertEqual(step.state.mode, "porter" if missing else "courier")
            self.assertEqual(purse.paid, 4 if last_day == 9 else 3)
            self.assertEqual(purse.held, 0)
            self.assertEqual(step.state.agreement.grain.awards, int(last_day == 9))
            self.assertEqual(step.checkpoint(), v.simulate(s, reference=True).checkpoint())
        self.assertIsNone(v.simulate(v.scenario(alternate=True, ridge=False)).state.porter)

    def test_exercise_the_actual_next_season_schedule(self):
        for split, last_day in product(((4, 2), (3, 3)), (9, 10)):
            s = v.scenario(split=split, last_day=last_day)
            run = v.start(s)
            with self.assertRaises(ValueError):
                run.advance(9).visit("claim_shift")
            end = run.advance(10)
            before = end.checkpoint()
            for action in ("claim_shift", "buy_market", "buy_foundry"):
                visit = end.visit(action)
                shift = action == "claim_shift"
                grant = last_day == 9 and shift == (split == (4, 2))
                self.assertEqual(visit.retry(), visit)
                self.assertEqual(visit.summary(), dict(action=action, granted=grant,
                                 claimed=shift and grant, loaves=int(grant and not shift),
                                 player=1-int(grant and not shift), stall=int(grant and not shift)))
                self.assertEqual(visit.ledger.stock, 0)
                self.assertEqual(visit.ledger.job[3], 4 if shift and grant else None)
            self.assertEqual(end.checkpoint(), before)

    def test_one_hop_account_and_no_donor_side_channel(self):
        for base in (v.scenario(), v.scenario(last_day=10), v.scenario(delivered=False),
                     v.scenario(split=(3, 3), restock=False)):
            unprivileged = None
            for donor, support, disclose in product(("Kit", "Maren"), (False, True), (False, True)):
                s = replace(base, donor=donor, support=support, disclose=disclose)
                result = v.simulate(s)
                expected = ("oven open", "two sacks", donor if disclose else None) if support else ("oven open",)
                self.assertEqual(result.view(90)["oven"], expected)
                self.assertEqual(result.view(90, support=False)["oven"], ("oven open",))
                self.assertNotIn(donor, result.view(90, disclose=False)["oven"])
                for reader in (24, 25):
                    self.assertEqual(result.view(reader)["oven"], ("oven open",))
                public = result.summary()
                del public["views"]["operator"]
                encoded = json.dumps(public, sort_keys=True)
                self.assertNotIn(donor, encoded)
                if unprivileged is None:
                    unprivileged = encoded
                self.assertEqual(encoded, unprivileged)
                other = replace(s, branch=2)
                self.assertEqual(contracts.account(other, result.state.agreement, 90), ("oven open",))
        result = v.simulate()
        row, = (row for row in result.history if row.kind == "oven")
        root, = row.parents
        self.assertEqual((result.history[root].kind, result.history[root].day), ("fill", 2))
        for i, row in enumerate(result.history):
            self.assertTrue(all(0 <= p < i and result.history[p].day <= row.day for p in row.parents))
        self.assertTrue(any(len(row.parents) > 1 for row in result.history))

    def test_oven_requires_both_local_documents_at_the_right_cut(self):
        s = v.scenario()
        a = v.simulate(s).state.agreement
        first, second, *others = a.fills
        for damaged in (replace(a, run=True), replace(a, branch=True),
                        replace(a, fills=(replace(first, destination=1), second, *others)),
                        replace(a, fills=(first, replace(second, path="courier"), *others)),
                        replace(a, grain=replace(a.grain, tickets=(second.ticket,))),
                        replace(a, grain=replace(a.grain, stock=(0, 0))),
                        replace(a, grain=replace(a.grain, binding=("river", "winter", False, "harvest")))):
            with self.assertRaises(ValueError):
                damaged.verify()
            self.assertEqual(contracts.account(s, damaged, 90), ("oven open",))
        # A reader with no support grant never traverses the private rows.
        class Hidden:
            def __eq__(self, other):
                raise AssertionError("read of private evidence")
        hidden = replace(a, evidence=Hidden())
        for reader in (24, 25):
            self.assertEqual(contracts.account(s, hidden, reader), ("oven open",))
        self.assertEqual(contracts.account(s, hidden, 90, support=False), ("oven open",))
        self.assertEqual(contracts.account(s, a, 90, disclose=False), ("oven open", "two sacks", None))

    def test_calendar_crossing_and_exact_retry(self):
        for split in ((4, 2), (3, 3)):
            s = v.scenario(last_day=10, split=split)
            runner = v.start(s)
            pending = runner.advance(9).state.agreement
            self.assertEqual((pending.grain.source, pending.grain.state), (1, "active"))
            previous = pending.fills[-1]
            replay, n = pending.settle(s, previous.day, previous.path, previous, reference=False)
            self.assertIs(replay, pending)
            self.assertEqual(n, 0)
            with self.assertRaises(ValueError):
                pending.settle(s, previous.day, "porter", previous, reference=False)
            for wrong in (replace(previous, destination=1-previous.destination),
                          replace(previous, run=2), replace(previous, branch=2)):
                with self.assertRaises(ValueError):
                    pending.settle(s, previous.day, previous.path, wrong, reference=False)
            final = runner.advance(10)
            grain = final.state.agreement.grain
            self.assertEqual((grain.state, grain.awards, grain.source), ("shortfall", 0, 1))
            self.assertEqual(grain.stock, pending.grain.stock)
            self.assertEqual(sum(r.kind == "late" for r in final.history), 1)
            self.assertEqual(runner.advance(10), final)

    def test_every_cut_restarts_in_either_solver(self):
        for s in (v.scenario(), v.scenario(restock=False, split=(3, 3)),
                  v.scenario(cancelled=False), v.scenario(last_day=10)):
            expected = v.simulate(s).checkpoint()
            for day in range(11):
                left = v.start(s, reference=bool(day & 1))
                prefix = left.advance(day)
                right = v.start(s, reference=not bool(day & 1))
                restored = right.restore(prefix.checkpoint())
                self.assertEqual(prefix.state, restored.state)
                self.assertEqual(prefix.history, restored.history)
                next_day = min(10, day + 1)
                self.assertEqual(left.advance(next_day).checkpoint(), right.advance(next_day).checkpoint())
                self.assertEqual(right.advance(10).checkpoint(), expected)

    def test_owner_fault_or_mixed_cut_rolls_back_everything(self):
        s = v.scenario(restock=False)
        runner = v.start(s)
        before = runner.advance(2)
        saved = runner.checkpoint()
        for owner, name in ((market, "settle"), (courier, "depart"), (event, "_hearing"),
                            (contracts.Agreement, "settle")):
            with patch.object(owner, name, side_effect=ValueError("producer fault")):
                with self.assertRaisesRegex(ValueError, "producer fault"):
                    runner.advance(5)
            self.assertIs(runner.result(), before)
        sale = v.start()
        opening = sale.advance(2)
        with patch.object(event, "_hearing", side_effect=RuntimeError("after sale")):
            with self.assertRaises(RuntimeError):
                sale.advance(3)
        self.assertIs(sale.result(), opening)
        wrong = courier.depart(True, False, reference=False)
        with patch.object(courier, "depart", return_value=wrong):
            with self.assertRaisesRegex(ValueError, "mixed fuel"):
                sale.advance(3)
        self.assertIs(sale.result(), opening)
        self.assertEqual(sale.advance(10), v.simulate())
        self.assertEqual(saved, runner.checkpoint())
        good = runner.advance(5).checkpoint()
        self.assertEqual(good, v.start(s, reference=True).advance(5).checkpoint())
        self.assertIn(b'"held":0', good)
        for damaged in (good[:-1], b"", bytearray(good), good + b" ", good.replace(b'"held":0', b'"held":6'),
                        v.start(replace(s, branch=2)).advance(5).checkpoint(),
                        v.start(replace(s, willing=3)).advance(5).checkpoint(),
                        v.start(replace(s, donor="Maren")).advance(5).checkpoint()):
            with self.assertRaises(ValueError):
                runner.restore(damaged)
            self.assertEqual(good, runner.checkpoint())
        runner.restore(saved)
        self.assertEqual(runner.advance(10), v.simulate(s))

    def test_caches_are_exact_immutable_and_expendable(self):
        v.clear_cache()
        base = v.simulate()
        cold = v.cache_info()
        warm = v.simulate()
        self.assertEqual(warm, base)
        for key, now in v.cache_info().items():
            self.assertGreater(now["hits"], cold[key]["hits"])
            self.assertEqual(now["misses"], cold[key]["misses"])
        self.assertEqual((base.work.arc_reads, base.work.ferry_decisions, base.work.operators,
                          base.work.grain_rows), (14, 6, 7, 6))
        ref = v.simulate(reference=True)
        self.assertEqual((ref.work.arc_reads, ref.work.ferry_decisions, ref.work.operators,
                          ref.work.grain_rows), (16, 128, 7, 33))
        detached = warm.summary()
        detached["society"]["wages"][0] = 10
        detached["timeline"].clear()
        self.assertEqual(v.simulate().summary(), base.summary())
        for changes in (dict(restock=False), dict(flood=False), dict(support=False),
                        dict(cancelled=False), dict(run=2), dict(permit=False, funds=5),
                        dict(permit=False, materials=1), dict(seed=0, split_customs=True, restock=False)):
            s = v.scenario(**changes)
            after = v.simulate(s)
            v.clear_cache()
            self.assertEqual(v.simulate(s), after)
            self.assertEqual(v.simulate(s, reference=True).checkpoint(), after.checkpoint())

    def test_numeric_aliases_and_overflow_are_refused(self):
        for field in fields(v.Scenario):
            if field.type is bool:
                with self.assertRaises(ValueError):
                    v.scenario(**{field.name: 1})
            if field.type is int:
                with self.assertRaises(ValueError):
                    v.scenario(**{field.name: True})
        for changes in (dict(split=(4, 2.0)), dict(split=[3, 3]), dict(split=(5, 1)),
                        dict(last_day=11), dict(acknowledged_at=3), dict(seed=2**32),
                        dict(run=0), dict(branch=2**32), dict(donor=""), dict(residents=99_999)):
            with self.assertRaises(ValueError):
                v.scenario(**changes)
        for value in (True, 1.0, -1, 1024):
            with self.assertRaises(ValueError):
                v.variant(value)
        with self.assertRaises(ValueError):
            v.simulate(reference=0)
        with self.assertRaises(ValueError):
            v.start().advance(True)
        with self.assertRaises(ValueError):
            v.simulate().view(90.0)
        cut = routes.district()._replace(now=2, dusk=4, closed=frozenset({1}))
        market.solve(cut, reference=False)
        for row in (cut._replace(now=2.0), cut._replace(closed=frozenset({True})),
                    cut._replace(sellers=cut.sellers[:-1] + (cut.sellers[-1]._replace(stock=True),))):
            self.assertEqual(row, cut)
            with self.assertRaises(ValueError):
                market.solve(row, reference=False)


if __name__ == "__main__":
    unittest.main()
