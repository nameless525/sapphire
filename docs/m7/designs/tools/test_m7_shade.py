"""D23, D27, D33 and D44. Directed cloth experiments with an independent scan."""
from collections import Counter
from dataclasses import replace
from hashlib import sha256
from itertools import combinations, product
import json
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_native_life as native
    from .test_m7_chronicle_soak import EVT_DEATH, EVT_MOVE
    from .valley import shade as s
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import test_m7_native_life as native
    from test_m7_chronicle_soak import EVT_DEATH, EVT_MOVE
    from valley import shade as s


START = s.Frame(s.Job())
SHORT = s._do(START, 1, "short", 4)
LONG = s._do(START, 1, "long", 2, seen=1)
FIRST = s._do(LONG, 1, "rise", 1)
BLOCKED = s._do(SHORT, 1, "rise", 1)
SWAP = s.Job(item=2, day=22, crew=(s.WING, s.BRACER, s.SKY), cut="mirror")
NEXT = s.Frame(SWAP)


def cold(journal):
    raw = journal.save()
    return s.Journal.load(raw, sha256(raw).digest())


def order(frame, name, x=0, day=1, actor=None):
    if actor is None:
        actor = frame.job.crew[s.role(name)]
    return s.Request(frame, s.Act(day, actor, name, x), 8)


def commit(request, current=None, **checks):
    return s.settle(current or request.frame, request, s.Check(request, True, **checks), s.ColdBioChain(7))


class Geometry(unittest.TestCase):
    def test_all_202500_labelled_cases(self):
        histogram = Counter()
        equal = different = 0
        for raw in product(range(1, 16), repeat=4):
            trials = []
            for tie in (1, 2, 4, 8):
                first, counts, _ = s.scan(raw, tie)
                if s.safe(raw, tie) != first:
                    self.fail((raw, tie, first))
                a, b = all(first[:2]), all(first[2:])
                if (a or b) != all(counts):
                    self.fail(("order fallback", raw, tie))
                histogram[a, b] += 1
                if all(counts):
                    trials.append((counts, a and b))
                    for i, kept in enumerate(first):
                        if kept:
                            continue
                        # If all pairs work, failure to go first requires
                        # two distinct singleton answers covering this tab.
                        p, q = (m & ~tie for m in (raw[2:] if i < 2 else raw[:2]))
                        self.assertTrue(p in s.BITS and q in s.BITS and p != q)
                        self.assertEqual(raw[i] & ~tie, p | q)
            for (left, both), (right, other) in combinations(trials, 2):
                if left == right:
                    equal += 1
                    different += both != other
        self.assertEqual(histogram, {(False, False): 80516, (True, False): 3456,
                                     (False, True): 3456, (True, True): 115072})
        self.assertEqual((equal, different), (13368, 288))

    def test_information_before_the_knot(self):
        for tie, sky, table, needed in ((2, False, 0x4141, 4), (2, True, 0x8988, 0),
                                        (8, False, 0x4162, 12), (8, True, 0x2121, 4)):
            target, decision = s.observation(START.job.reach, tie, sky)
            self.assertEqual(target, table)
            self.assertEqual(decision.information(12), (needed,))
            self.assertEqual(decision.information(4), () if needed == 12 else (needed,))
            if needed == 12:
                self.assertEqual(decision.policy(4), {0: (), 4: (2,)})
                answer, bad = decision.obstruction(4)
                self.assertEqual((answer, bad[0], bad[1]), (0, 0, 8))
            else:
                self.assertIsNone(decision.obstruction(4))

    def test_counterfactual_changes_collide(self):
        # Two separate retrospective rescues, with a physical hole at edit 3.
        legal = works = 0
        for edit in range(4):
            frame = LONG if edit & 1 else SHORT
            try:
                frame = commit(order(frame, "rise", 1 + (edit >> 1)))
            except ValueError:
                self.assertEqual(edit, 3)
                continue
            legal |= 1 << edit
            if frame.dry("moon")[0]:
                works |= 1 << edit
        self.assertEqual((legal, works), (7, 6))
        self.assertEqual(s.Cube(("brace", "wing"), legal).edits(0, works), (1, 2))
        self.assertEqual(SHORT.dry("rise"), (3, 0))
        self.assertEqual(LONG.dry("rise"), (1, 1))
        self.assertEqual(s.choose(START, s.Journal(), minimum=15)[0], "long")
        for limits in (dict(minutes=5), dict(reserve=1)):
            self.assertIsNone(s.choose(START, s.Journal(), minimum=15, **limits)[0])

    def test_malformed_reach_missing_support_and_no_admissible_brace(self):
        for tab in (False, True, 1.0, -1, 0, 16):
            for control in (s.safe, s.scan, s.observation):
                self.assertRaises(ValueError, control, (tab, 1, 1, 1), 1)
        for tabs in ((3, 6, 9), [3, 6, 9, 10], "369a"):
            self.assertRaises(ValueError, s.safe, tabs)
        self.assertRaises(ValueError, s.safe, START.job.reach, 16)
        self.assertEqual(s.safe((1, 2, 1, 4), 1), (0, 0, 0, 0))
        for job in (s.Job(blocked=10), s.Job(lengths=0), s.Job(short=False, lengths=1)):
            self.assertIsNone(s.choose(s.Frame(job), s.Journal())[0])
            self.assertRaises(ValueError, s.prepare, job, s.Journal(), s.ColdBioChain(7), seen=1)

    def test_shared_balcony_hooks(self):
        # Four planters, one selected by each of two owners. Compute fit
        # afresh from sunlight, individual reach and the hooks free for use.
        sun = (4, 6, 7, 3)
        reach = ((1, 2), (2, 3), (1, 3, 4), (2, 4))
        need = (4, 5, 3, 3)
        tabs = tuple(sum(1 << (h-1) for h in hooks if sun[h-1] >= need[i])
                     for i, hooks in enumerate(reach))
        taken = 4
        self.assertEqual(s.certify(tabs, taken, lambda i, x, j, y: x != y), s.safe(tabs, taken))
        # A spreading vine obscures the neighboring hook, or the two
        # pots would draw on the same remaining length of twine.
        for fit in (lambda i, x, j, y: abs(x-y) > 1,
                    lambda i, x, j, y: x != y and (i, j) != (0, 3),
                    lambda *args: None):
            self.assertRaisesRegex(ValueError, "coupled", s.certify, tabs, taken, fit)

    def test_independence_against_physical_settlement_in_either_order(self):
        # Exercise every reachable pair, including a collision, on both rails.
        for cut, method, rail, blocked in product(s.CUTS, s.METHODS, (1, 2), range(16)):
            job = s.Job(cut=cut, rail=rail, blocked=blocked)
            x = job.ties[s.METHODS.index(method)]
            if blocked & s.BITS[x - 1]:
                self.assertRaises(ValueError, s._do, s.Frame(job), 1, method, x)
                continue
            prepared = s._do(s.Frame(job), 1, method, x)

            def physical(i, a, j, b):
                wing = s._do(prepared, 1, s.SHAPES[i], a)
                sky = s._do(prepared, 1, s.SHAPES[j], b)
                if a == b:
                    self.assertRaisesRegex(ValueError, "loop taken", s._do, wing, 2, s.SHAPES[j], b)
                    self.assertRaisesRegex(ValueError, "loop taken", s._do, sky, 2, s.SHAPES[i], a)
                    return False
                after_wing = s._do(wing, 2, s.SHAPES[j], b)
                after_sky = s._do(sky, 2, s.SHAPES[i], a)
                self.assertEqual(after_wing.work, after_sky.work)
                return True

            kept = s.certify(job.reach, blocked | prepared.work.occupied, physical)
            self.assertEqual(kept, tuple(prepared.dry(p)[1] for p in s.SHAPES))


class Settlement(unittest.TestCase):
    def test_schedule_and_sealed_draw(self):
        census = [(i, native.REGIONS[i % 3], i % 5 == 0) for i in range(1, 12289)]
        lives = s.ColdBioChain(7)
        candidates = [i for i, region, _ in census if region == "river"
                      and lives.resolve(i, 1).home_district == 7]
        self.assertEqual(candidates[:4], list(s.NAMES))
        self.assertTrue(set(s.NAMES).isdisjoint(native.sample(7, census)))
        req = order(SHORT, "rise", 1, day=2)
        for kind, target in ((EVT_DEATH, 0), (EVT_MOVE, 8)):
            lives = s.ColdBioChain(7)
            lives.append_event(s.WING, 2, kind, target)
            lives = s.ColdBioChain.load(7, lives.save())
            self.assertRaisesRegex(ValueError, "absent", s.settle, SHORT, req, s.Check(req, True), lives)
            self.assertEqual(lives.resolve(s.WING, 1).home_district, 7)
            self.assertTrue(lives.resolve(s.WING, 1).alive)
            # The actual short knot survives. The sky maker still has an appointment.
            self.assertEqual(s._do(SHORT, 2, "sun", 2, lives=lives).work.brace, 4)

    def test_every_authority_is_current_and_personal(self):
        req = order(SHORT, "rise", 1)
        check = s.Check(req, True)
        lives = s.ColdBioChain(7)
        for f in ("willing", "access", "title", "assigned", "support", "grip", "independent"):
            self.assertRaises(ValueError, s.settle, SHORT, req, replace(check, **{f: False}), lives)
        for invalid in (replace(check, approved=replace(req, session=9)), replace(check, revoked=True),
                        replace(check, minutes=3)):
            self.assertRaises(ValueError, s.settle, SHORT, req, invalid, lives)
        for job in (s.Job(branch=2), s.Job(world=3), s.Job(rail=2), s.Job(item=55)):
            self.assertRaises(ValueError, s.settle, replace(SHORT, job=job), req, check, lives)
        self.assertEqual(commit(req, grip=False, adapted=True), commit(req))
        for action, x in (("rise", 1), ("moon", 1), ("pin_moon", 0), ("cuff", 0), ("buy", 0)):
            for actor in s.NAMES:
                if actor != SHORT.job.crew[s.role(action)]:
                    self.assertRaises(ValueError, commit, order(SHORT, action, x, actor=actor))
        self.assertRaises(ValueError, commit, order(SHORT, "rise", 1, day=5))
        self.assertRaises(ValueError, commit, order(START, "moon", 1))
        self.assertRaises(ValueError, commit, order(SHORT, "rise", 3))
        self.assertRaises(ValueError, commit, order(START, "short", 4), minimum=15)
        self.assertRaises(ValueError, commit, order(START, "long", 2), reserve=1)

    def test_race_stale_prefix_and_idempotent_retry(self):
        requests = order(SHORT, "rise", 1), order(SHORT, "moon", 1)
        for a, b in (requests, requests[::-1]):
            first = commit(a)
            self.assertIs(commit(a, first), first)
            self.assertRaisesRegex(ValueError, "changed prefix", commit, b, first)
            self.assertRaisesRegex(ValueError, "loop taken", commit, order(first, b.act.action, 1))
            self.assertEqual((first.work.minutes, first.work.wear), (7, 2))
        for x in (False, 0, 4.0, 5):
            self.assertRaises(ValueError, order, SHORT, "rise", x)
        for req in (dict(crew=(s.WING, s.WING, s.SKY)), dict(crew=(12, 13, 14)),
                    dict(world=True), dict(branch=0), dict(item=-1), dict(cut="bad")):
            self.assertRaises(ValueError, s.Job, **req)
        self.assertRaises(ValueError, s.Check, requests[0], 1)

    def test_an_appointment_cannot_spend_its_last_minute_twice(self):
        cuff = commit(order(BLOCKED, "cuff"))
        finished = commit(order(cuff, "sun", 2))
        self.assertEqual(finished.work.minutes, 15)
        self.assertRaisesRegex(ValueError, "closing time", commit, order(finished, "buy"))
        self.assertEqual((finished.work.stall.stock, finished.work.cord), (1, 0))
        later = commit(order(finished, "buy", day=2))
        self.assertEqual((later.work.stall.stock, later.work.cord), (0, 1))
        self.assertRaises(ValueError, commit, order(later, "retie", 2, day=2))

    def test_actual_sleeve_purchase_cut_and_fresh_fold(self):
        cuff = commit(order(START, "cuff"))
        self.assertEqual(cuff.work.cord, 1)
        self.assertRaises(ValueError, commit, order(cuff, "long", 2))
        self.assertRaises(ValueError, commit, order(cuff, "cuff"))
        self.assertRaises(ValueError, commit, order(LONG, "cuff"))
        self.assertRaises(ValueError, commit, order(BLOCKED, "retie", 2))
        purchase = order(BLOCKED, "buy", day=4)
        self.assertRaises(ValueError, commit, purchase, seller=False)
        bought = commit(purchase)
        self.assertEqual(bought.work.cord, 2)
        self.assertIs(commit(purchase, bought), bought)
        self.assertRaises(ValueError, commit, order(bought, "buy", day=4))
        self.assertRaises(ValueError, commit, order(bought, "retie", 2, day=4), support=False)
        self.assertRaises(ValueError, commit, order(bought, "retie", 2, day=4, actor=s.SKY))
        fixed = commit(order(bought, "retie", 2, day=4))
        self.assertEqual(fixed.work.payload, bytes((2, 1, 0, 0)))
        self.assertEqual(fixed.dry("moon"), (8, 8))
        self.assertEqual(fixed.dry("sun"), (8, 8))
        self.assertFalse(fixed.work.cuff)
        done = commit(order(fixed, "moon", 4, day=4))
        self.assertIs(commit(purchase, done), done)
        self.assertEqual(done.work.payload, bytes((2, 1, 4, 0)))
        self.assertEqual((done.work.wear, done.work.minutes, done.work.scrap, done.work.cord),
                         (4, 21, 1, 0))
        book = s.trade.restart(done.work.stall)
        self.assertEqual((book.stock, book.balances[:2]), (0, ((4, 0), (8, 1))))
        self.assertEqual(len(book.window), 1)
        for i in range(len(done.rows) + 1):
            # Restore every accepted prefix, reissue remaining actions on fresh decisions.
            prior = s.Frame(done.job, done.rows[:i])
            restored, = cold(s.Journal((prior,))).visits
            self.assertEqual(prior, restored)
            for row in done.rows[i:]:
                restored = commit(s.Request(restored, row.act, 90), release=row.released)
            self.assertEqual(restored, done)
        collision = s._do(s._do(SHORT, 1, "rise", 2), 2, "buy")
        self.assertRaisesRegex(ValueError, "loop taken", s._do, collision, 2, "retie", 2)
        self.assertEqual(collision.work.cord, 2)
        self.assertRaises(ValueError, s._do, fixed, 3, "sun", 4)
        self.assertRaises(ValueError, s._do, fixed, 4, "retie", 2)

    def test_cold_load_replays_accounting_and_masks(self):
        archive = s.Journal((FIRST,))
        raw = archive.save()
        self.assertRaises(ValueError, s.Journal.load, raw, sha256(s.Journal((BLOCKED,)).save()).digest())
        for slot, key, wrong in ((2, "cord", 1), (2, "minutes", 0), (2, "wing", True),
                                 (2, "pose", "dive"), (0, "branch", True)):
            data = json.loads(raw)
            data[0][0][slot][key] = wrong
            edited = json.dumps(data, sort_keys=True, separators=(",", ":")).encode()
            self.assertRaises(ValueError, s.Journal.load, edited, sha256(edited).digest())
        for edited in (raw + b" ", raw[:-2], raw.replace(b"02010000", b"020200ff"),
                       raw.replace(b'"loop":1', b'"loop":2'), raw.replace(b'"loop":1', b'"loop":false')):
            self.assertNotEqual(raw, edited)
            self.assertRaises(ValueError, s.Journal.load, edited, sha256(edited).digest())
        self.assertRaises(ValueError, s.Journal, (LONG, LONG))
        self.assertRaises(ValueError, s.Journal, (LONG, replace(NEXT, job=replace(SWAP, branch=2))))
        self.assertRaises(ValueError, s.Journal, (FIRST,), ((1, 3),))


class Evidence(unittest.TestCase):
    def test_private_answers_missing_message_and_unpinned_sample(self):
        baseline = SHORT.inspect(visible=True)
        self.assertFalse(SHORT.inspect(visible=False))
        self.assertEqual(baseline["fit"][0], (3, 0))
        for words in ((), ("moon",), ("sun",), ("moon", "sun"), ("pass",)):
            q = s.Question(SHORT, 4, words)
            self.assertEqual(q.source.inspect(visible=True), baseline)
            self.assertEqual(q.source.dry("rise", follow_pin=True), (3, 0))
            self.assertEqual(commit(order(q.source, "rise", 1)).work, BLOCKED.work)
        for sample, loop in (("moon", 2), ("sun", 1)):
            pinned = s._do(SHORT, 1, "pin_" + sample)
            self.assertEqual(pinned.dry("rise"), (3, 0))
            self.assertEqual(pinned.dry("rise", follow_pin=True), (3, loop))
            req = order(pinned, "rise", loop)
            lifted = s._do(pinned, 1, "unpin")
            self.assertRaisesRegex(ValueError, "prefix", commit, req, lifted)
            self.assertEqual(lifted.inspect(visible=True), baseline)
            self.assertEqual(lifted.work.minutes, SHORT.work.minutes + 2)
            self.assertEqual(commit(req).dry(sample)[0], 3 ^ loop)
            # Her sample reserved nothing. She can still choose differently.
            self.assertEqual(s._do(pinned, 1, "sun", 2).work.sample, "")
        self.assertEqual(SHORT.inspect(visible=True), baseline)

    def test_interruption_rechecks_audience_after_a_cold_cut(self):
        q = s.Question(SHORT, 4, ("sun",))
        pair = (s.WING, s.SKY)
        checks = dict(willing=(True, True), supported=True, release=True)
        self.assertEqual(q.resume(SHORT, 5, 4, pair, **checks), "")
        closed = q.interrupt()
        self.assertIs(closed.interrupt(), closed)
        archive = cold(s.Journal((SHORT,), topics=(closed,)))
        loaded, = archive.visits
        closed, = archive.topics
        self.assertRaises(ValueError, s.Journal, (SHORT,), topics=(q,))
        self.assertRaises(ValueError, s.Journal, (SHORT,), topics=(closed, closed))
        self.assertRaises(ValueError, s.Journal, (LONG,), topics=(closed,))
        self.assertEqual(closed.resume(loaded, 5, 4, pair, **checks), "Shall I leave this wing loose?")
        finished = s._do(loaded, 4, "moon", 1)
        self.assertEqual(closed.resume(finished, 5, 4, pair, **checks), "You finished it.")
        self.assertNotEqual(finished.inspect(visible=True)["edge"],
                            finished.inspect(visible=True, turned=True)["edge"])
        for key in checks:
            self.assertEqual(closed.resume(finished, 5, 4, pair, **{**checks, key: False}), "")
        for willing in ((False, True), (True, False), (1, 1)):
            self.assertEqual(closed.resume(finished, 5, 4, pair, **dict(checks, willing=willing)), "")
        for frame, session, day, audience in ((loaded, 4, 4, pair), (loaded, 5, 3, pair),
                                               (loaded, 5, 4, (*pair, s.OTHER)),
                                               (LONG, 5, 4, pair), (NEXT, 5, 4, pair)):
            self.assertEqual(closed.resume(frame, session, day, audience, **checks), "")
        refusal = s.Question(SHORT, 4, ("pass",)).interrupt()
        self.assertEqual(refusal.resume(loaded, 5, 4, pair, **checks), "")

    def test_costly_choice_needs_actual_witness_use_and_release(self):
        seen = s.Journal((FIRST,))
        self.assertEqual(s.choose(NEXT, seen), ("long", {"rise": 1}))
        for changes in (dict(spare=0), dict(reserve=1), dict(minutes=5)):
            self.assertEqual(s.choose(NEXT, seen, **changes)[0], "short")
        acted = order(START, "long", 2)
        masked = commit(acted, seen=1, identified=0, release=True)
        missed = s._do(masked, 1, "rise", 1)
        self.assertEqual(FIRST.inspect(visible=True), missed.inspect(visible=True))
        self.assertNotEqual(FIRST.rows, missed.rows)
        for witness in (LONG, missed, s._do(LONG, 1, "rise", 1, release=False),
                        s._do(s._do(START, 1, "long", 2, seen=1, release=False), 1, "rise", 1),
                        s._do(s._do(LONG, 1, "moon", 4), 2, "rise", 1),
                        s._do(s._do(START, 1, "short", 4, seen=1), 1, "rise", 1)):
            self.assertEqual(s.choose(NEXT, s.Journal((witness,))), ("short", {}))
        for revision in (1, 2):
            retired = seen.retire(FIRST, revision)
            self.assertEqual(retired.retire(FIRST, revision), retired)
            self.assertEqual(s.choose(NEXT, cold(retired)), ("short", {}))
        self.assertRaises(ValueError, seen.retire, missed, 1)
        self.assertRaises(ValueError, seen.remember, replace(SWAP, branch=2))
        # The later beneficiary must have this particular role on the new frame.
        alternative = replace(SWAP, crew=(s.WING, s.OTHER, s.SKY), rail=2)
        self.assertEqual(seen.remember(alternative), {})
        lower = s._do(s._do(START, 1, "long", 2, seen=2), 1, "moon", 4)
        sky_job = replace(SWAP, crew=(s.SKY, s.WING, s.BRACER))
        self.assertEqual(s.Journal((lower,)).remember(sky_job), {"moon": 1})

    def test_live_retraction_beats_an_earlier_plan_in_either_direction(self):
        archive = s.Journal((FIRST,))
        retired = archive.retire(FIRST, 1)
        for journal, stale, name, loop in ((archive, retired, "long", 4),
                                            (retired, archive, "short", 2)):
            request = order(NEXT, name, loop, day=22)
            proof = s.Check(request, True, policy="Return a turn")
            self.assertRaisesRegex(ValueError, "changed choice", s.settle,
                                   NEXT, request, proof, s.ColdBioChain(7), stale)
            current = s.settle(NEXT, request, proof, s.ColdBioChain(7), journal)
            self.assertEqual(current.work.brace, loop)
            self.assertEqual(current, commit(request))  # A direct personal decision is also possible.

    def test_personal_window_counts_missed_and_second_turns_only_once(self):
        def visit(n, seen=1, second=False, crew=START.job.crew):
            start = s.Frame(s.Job(item=n, day=n * 10, crew=crew))
            frame = s._do(start, n * 10, "long", 2, seen=seen)
            if second:
                frame = s._do(frame, n * 10, "moon", 4)
            return s._do(frame, n * 10, "rise", 1)

        later = replace(SWAP, item=9, day=90)
        first = visit(1)
        unseen = visit(2, seen=0)
        others = visit(3, crew=(s.BRACER, s.WING, s.OTHER))
        # The owner does no work during somebody else's appointment.
        away = visit(3, crew=(s.BRACER, s.OTHER, s.SKY))
        self.assertEqual(s.Journal((first, unseen, away)).remember(later), {"rise": 10})
        self.assertEqual(s.Journal((first, unseen, away, visit(4, second=True))).remember(later), {})
        self.assertEqual(s.Journal((first, others)).remember(later), {"rise": 30})
        self.assertEqual(s.Journal((first, others)).retire(others, 1).remember(later), {"rise": 10})


class Visits(unittest.TestCase):
    def test_rehearsal_rejects_ambiguous_dates(self):
        for bad in (dict(missed=(True,)), dict(cut=12), dict(poses=(True,) * 12),
                    dict(withdrawals=((13, (1,)),)), dict(withdrawals=((2, (2,)),)),
                    dict(withdrawals=((2, (1,)), (2, (1,))))):
            self.assertRaises(ValueError, s.rehearsal, **bad)

    def test_later_answer_never_changes_preparation_or_the_first_knot(self):
        for rule in s.RULES:
            moon = s.rehearsal(rule)[1]
            sun = s.rehearsal(rule, sky=(1,) * 12)[1]
            for a, b in zip(moon.visits, sun.visits):
                first = next(i for i, row in enumerate(a.rows) if row.act.actor == s.SKY)
                self.assertEqual(a.rows[:first], b.rows[:first])
                self.assertEqual(a.work.disc, "moon")
                self.assertEqual(b.work.disc, "sun")

    def test_studio_is_a_projection_of_settled_histories(self):
        data = s.studio()
        self.assertEqual(json.loads(json.dumps(data)), data)
        self.assertEqual([(r["rise"], r["dive"]) for r in data["trials"]],
                         [([5, 13], [12, 13]), ([8, 20], [12, 20]), ([12, 24], [12, 24]),
                          ([12, 20], [12, 20]), ([12, 20], [12, 13])])
        for key, rows in data["histories"].items():
            full = key == "seen"
            self.assertEqual(len(rows), 12)
            self.assertEqual("".join(str(r["loop"]) for r in rows),
                             "244244244244" if full else "224244244244")
            self.assertEqual(sum(r["first"] == "wing" for r in rows), 11 + full)
            self.assertEqual(sum(r["cost"] for r in rows), 19 + full)
            for n, row in enumerate(rows):
                self.assertEqual(row["day"], 1 + 21*n)
                self.assertEqual(row["cost"] + row["cuff"], 2)
                self.assertEqual(len({row["loop"], row["wingLoop"], row["skyLoop"]}), 3)
        for fit in data["fits"]:
            for method in fit["methods"]:
                job = s.Frame(s.Job(cut=fit["id"]))
                tied = s._do(job, 1, method["id"], method["loop"])
                for i, option in enumerate(method["first"]):
                    self.assertEqual(s.loops(tied.dry(s.SHAPES[i])[1]), method["safe"][i])
                    for knot in option:
                        actual = s._do(tied, 1, s.SHAPES[i], knot["loop"])
                        other = s.SHAPES[2:] if i < 2 else s.SHAPES[:2]
                        self.assertEqual(knot["reply"], [s.loops(actual.dry(p)[0]) for p in other])
        self.assertEqual([scene["revision"] for scene in data["repair"]], [0, 1, 2, 2, 3, 4, 5])
        self.assertEqual([scene["minutes"] for scene in data["repair"]], [0, 3, 7, 7, 9, 17, 21])

    def test_all_165_cold_cuts_and_withdrawal_dates(self):
        for missed, withdrawals in product(((), (1,), (2,), (3,), (5, 7)),
                                            ((), ((2, (1,)),), ((5, (1, 3)),))):
            want = s.rehearsal(missed=missed, withdrawals=withdrawals)
            for cut in range(1, 12):
                got = s.rehearsal(missed=missed, withdrawals=withdrawals, cut=cut)
                self.assertEqual(got, want)

    def test_all_4096_upper_histories_and_no_prediction_advantage(self):
        # Branch *after* paying for a brace. Both complete subtrees start
        # with the same decision, down to who still has an unmended cuff.
        lives = s.ColdBioChain(7)
        counts, spends = Counter(), Counter()
        totals = [0, 0, 0, 0]
        baseline = {}
        cheap_cost = 0
        for f in s.rehearsal("Cheapest")[1].visits:
            # The cheapest policy never consults history. Branch each date
            # independently from its actual brace and any mended sleeve.
            prefix = s.Frame(f.job, tuple(e for e in f.rows if e.act.action in (*s.METHODS, "cuff")))
            cheap_cost += f.job.lengths - int(prefix.work.cuff)
            for pose in ("rise", "dive"):
                _, early = s.finish(prefix, pose, "moon", lives)
                baseline[f.job.day, pose] = early

        def visit(journal, score, cost, cheap):
            n = len(journal.visits)
            if n == 12:
                counts[score] += 1
                for i, amount in enumerate((score, cost, cheap, cheap_cost)):
                    totals[i] += amount
                return
            crew = (s.WING, s.BRACER, s.SKY) if n % 2 else (s.BRACER, s.WING, s.SKY)
            cut = ("plain", "mirror", "loose")[n % 3]
            job = s.Job(item=n+1, day=n*21+1, cut=cut, crew=crew, short=n != 0)
            frame, _ = s.prepare(job, journal, lives, seen=1)
            long = frame.rows[0].act.action == "long"
            self.assertEqual(frame.work.cuff, not long)
            for pose in ("rise", "dive"):
                done, early = s.finish(frame, pose, "moon", lives)
                usual = baseline[job.day, pose]
                self.assertEqual(usual, not n or cut == "loose" or pose == "dive")
                self.assertEqual(early, usual or long)
                if long and n:
                    self.assertNotEqual(cut, "loose")
                    spends[n, pose] += 1 << (11-n)
                visit(s.Journal(journal.visits + (done,)), score + early, cost + 1 + long,
                      cheap + usual)

        visit(s.Journal(), 0, 0, 0)
        self.assertEqual((sum(counts.values()), counts[12], min(counts), counts[5]), (4096, 1240, 5, 2))
        self.assertEqual(totals, [43148, 69912, 34816, 53248])
        self.assertEqual(sum(spends.values()), 16664)
        self.assertEqual(2 * (totals[0] - totals[2]), totals[1] - totals[3])
        for n in range(1, 12):
            self.assertEqual(spends[n, "rise"], spends[n, "dive"])

    def test_all_ordinary_service_selections(self):
        # One ordinary dispatch. Existing D44 graph validation also checks
        # every delayed door, including the later counter transaction.
        cut = ("river", "one", s.BRACER, 1)
        graph = {"home": ("resident", cut, 1, (), ("rail",)),
                 "rail": ("dispatch", cut, 1, (), tuple(s.MINUTES))}
        graph.update({action: ("door", cut, 1, (), ()) for action in s.MINUTES})
        for mask in range(256):
            enabled = {name for i, name in enumerate(native.SERVICES) if mask & (1 << i)}
            self.assertTrue(native.local("home", graph, enabled, cut, 1))
            altered = dict(graph, buy=("travel", cut, 1, (), ()))
            self.assertEqual(native.local("home", altered, enabled, cut, 1), "travel" in enabled)
        self.assertTrue(native.local("home", graph, (), cut, 1))


if __name__ == "__main__":
    unittest.main()
