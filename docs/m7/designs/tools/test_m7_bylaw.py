"""D29/D33/D34. The Alley of Ovens, two decisions and one adult successor.

Use Python 3.9+ with -ISB. Optional --native PATH compares fixed records
with an already built, trusted bylaw/main.rs. No compiler runs here.
"""
import argparse
from collections import Counter
from dataclasses import replace
from itertools import product, permutations
from pathlib import Path
from random import Random
from struct import pack, pack_into
import subprocess
import sys
import unittest

if __package__:
    from .bylaw import market as m, play, policy as p, street as s, studio
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from bylaw import market as m, play, policy as p, street as s, studio


NATIVE = None
BOTH = (4, 5)


def vote(st, choice="both"):
    draft = s.sign(st, st.seat, s.consider(st), choice)
    return s.enact(draft, draft.pending)


def arrived(st):
    return st.visits[-1].sale.route


def balance(shop):
    return (shop.coins + shop.guide + shop.toll + shop.payer + shop.street + shop.helper,
            shop.warm + shop.cold + shop.pies)


class Market(unittest.TestCase):
    def test_all_studio_omissions(self):
        projection = studio.data()
        self.assertEqual(studio.render(projection), studio.DEST.read_bytes())
        self.assertEqual(len(projection["schedules"]), 90)
        prompts = {}
        data, expect = bytearray(), bytearray()
        weights = tuple(q.terms(s.TIN) for q in play.REQUESTS)
        for stops, trace in projection["schedules"].items():
            self.assertIn(trace["ask"], ("none", "four"))
            prefix = stops[0], tuple(sorted(stops[1:3])), stops[3]
            prompts.setdefault(prefix, []).append(trace)
            for choice in projection["choices"]:
                row = trace["runs"][choice]
                self.assertEqual(row["season"], bool(row["match"][-1]))
                self.assertEqual(row["standing"], all(row["match"][:-1]))
                possible = [set() for _ in range(3)]
                for place, who in zip(stops, row["w"]):
                    possible["ICW".index(place)].add(who)
                self.assertEqual(len(row["match"]), 5)
                for omit, answer in enumerate(row["match"]):
                    valid = {t for t in product(*possible) if len(set(t)) == 3 and omit not in t}
                    self.assertEqual(tuple(answer) if answer else None, min(valid) if valid else None)
                self.assertEqual(row["cash"], 48 + 4 * row["standing"] - row["earned"])
                self.assertEqual(row["earned"] + row["free"], 2)
                self.assertEqual(row["before"], 4 + 6 * 6 - row["earned"])
                self.assertEqual(row["day7"], row["before"] + 6)
                self.assertEqual(row["cash"], row["day7"] + (6 if row["jun"] == "lane" else 2))
                # Rebuild these six equal-profile inputs from the published
                # table alone. The compiler needs only distinct local ordinals.
                claims = tuple(sorted((who + 1, "ICW".index(place), 17)
                                      for place, who in zip(stops, row["w"])))
                data += frame(claims, (), weights)
                terms = (p.UP[17], p.UP[17] if row["standing"] else 0)
                expect += pack("<B3xH2xQQQQ", 1, row["score"], *terms, *terms)
        if NATIVE:
            compare(self, data, expect)
        self.assertEqual(len(prompts), 33)
        uncertain = 0
        for group in prompts.values():
            self.assertEqual(len({q["ask"] for q in group}), 1)
            self.assertEqual(len({q["runs"]["none"]["jun"] for q in group}), 1)
            uncertain += len({q["runs"]["four"]["jun"] for q in group}) > 1
        self.assertEqual(uncertain, 12)

    def test_prefix_advice_across_all_balanced_orders(self):
        shifts = ((), (4,), (5,), BOTH, "ask")
        seen, transitions, changes = Counter(), Counter(), Counter()
        counts_only = {}
        total = calls = 0
        for stops in sorted(set(permutations("IICCWW"))):
            runs = [play.run(cover, stops="".join(stops)) for cover in shifts]
            for shift, run in zip(shifts, runs):
                self.assertEqual(balance(run.later.shop), (196, 32))
                if arrived(run.later) == "lane":
                    seen[shift] += 1
            free, _, _, both, ask = runs
            for i in range(3):
                self.assertEqual(Counter(r[i] for r in s.docket(free.before)[0]),
                                 Counter(r[i] for r in s.docket(both.before)[0]))
            transitions[arrived(free.later), arrived(both.later)] += 1
            changes[both.later.shop.coins - free.later.shop.coins] += 1
            self.assertEqual(ask.later.shop.coins, max(run.later.shop.coins for run in runs[:4]))
            total += ask.later.shop.coins
            calls += ask.later.shop.helper
            # Give the counts-only planner perfect foresight for day five.
            key = (tuple(sorted(stops[:3])), stops[3])
            best = counts_only.setdefault(key, [0, 0])
            for early in (0, 1):
                best[early] += max(runs[early].later.shop.coins, runs[early + 2].later.shop.coins)
        self.assertEqual((calls, total, sum(map(max, counts_only.values()))), (24, 4584, 4542))
        self.assertEqual([seen[x] for x in shifts], [48, 48, 0, 48, 72])
        self.assertEqual(transitions, {("road", "lane"): 24, ("lane", "road"): 24,
                                       ("lane", "lane"): 24, ("road", "road"): 18})
        self.assertEqual(changes, {2: 24, -6: 24, -2: 42})
        # Fewer signed observations defeat the four-day prompt.
        missing = play.trials("ask", withheld=(3,))
        self.assertEqual(missing.shop.helper, 0)
        self.assertEqual(play.run("ask", curfew=True).later.shop.coins,
                         play.run((), curfew=True).later.shop.coins - 1)

    def test_identical_counts_different_access(self):
        free = play.run()
        cover = play.run(BOTH)
        a, b = (s.docket(scene.before)[0] for scene in (free, cover))
        for i in range(3):
            self.assertEqual(Counter(row[i] for row in a), Counter(row[i] for row in b))
        self.assertEqual(p.objection(a, (), 17, True), ("witnesses", (0, 1), 2, 3))
        self.assertEqual(p.objection(b, (), 17, True), ())
        self.assertEqual(s.board(free.first), ((17,), 97, ()))
        self.assertEqual(s.board(cover.first), ((17,), 97, (17,)))
        self.assertEqual(arrived(free.first), arrived(cover.first))
        self.assertEqual((arrived(free.later), arrived(cover.later)), ("road", "lane"))
        self.assertEqual((free.later.shop.free_evenings, cover.later.shop.free_evenings), (2, 0))
        self.assertEqual((free.later.shop.helper, cover.later.shop.helper), (0, 2))
        self.assertEqual((free.later.shop.coins, cover.later.shop.coins), (48, 50))
        self.assertEqual(cover.later.visits[:7], cover.first.visits)

    def test_all_safeguards_and_payments(self):
        for x in range(64):
            order = m.Order(1, 1 if x & 1 else 2, bool(x & 2), bool(x & 4),
                            bool(x & 8), bool(x & 32), not x & 16)
            start = s.Street()
            st = s.deliver(s.issue(start, start.seat, order), order)
            act = st.visits[0]
            self.assertEqual(act.sale.profile, x)
            self.assertEqual(act.sale.route, "trial")
            self.assertEqual(st.shop.cloth, 13 - int(bool(x & 2)))
            self.assertEqual(st.shop.guide, 2 * bool(x & 4))
            self.assertEqual(st.shop.oil, 12 - int(bool(x & 8)))
            self.assertEqual(st.shop.street, int(bool(x & 32)))
            self.assertEqual(balance(st.shop), (196, 32))
            self.assertLess(act.sale.arrival - act.sale.at_gate, 12)
        self.assertEqual(s.observe(act).fact >> 13, 65537)

    def test_single_use_and_independent_choices(self):
        order = m.Order(0)
        st = s.Street()
        one = s.issue(st, st.seat, order)
        self.assertRaises(ValueError, s.issue, one, st.seat, order)
        self.assertRaises(ValueError, s.consider, one)
        first = s.deliver(one, order)
        self.assertIsNone(first.permit)
        self.assertEqual(arrived(s.deliver(first, order)), "road")
        self.assertEqual(arrived(s.deliver(one, m.Order(1))), "road")
        self.assertEqual(arrived(s.deliver(s.advance(one, 2), order)), "road")
        later = s.appoint(one, replace(one.seat, tenure=2))
        self.assertEqual(arrived(s.deliver(later, order)), "road")
        self.assertRaises(ValueError, s.issue, later, one.seat, order)
        for field in ("lane_clear", "gate_staff"):
            road = s.deliver(one, order, m.Shift(**{field: False}))
            self.assertEqual(arrived(road), "road")
            self.assertIsNone(s.observe(road.visits[-1]))
        for shift in (m.Shift(higher_ban=True), m.Shift(prefers_road=True)):
            self.assertEqual(arrived(s.deliver(one, order, shift)), "road")
        for shift in (m.Shift(carrier_accepts=False), m.Shift(alternative=6),
                      m.Shift(lane_clear=False, road_clear=False), m.Shift(present=False)):
            refused = s.deliver(one, order, shift)
            self.assertEqual(arrived(refused), "decline")
            self.assertEqual(refused.shop, one.shop)
        for attr, condition in (("escort", m.Shift(guide_accepts=False)),
                                ("lantern", m.Shift()), ("wrap", m.Shift())):
            want = m.Order(0, **{attr: True})
            base = replace(st, shop=replace(st.shop, oil=0, cloth=0))
            self.assertEqual(arrived(s.deliver(s.issue(base, st.seat, want), want, condition)),
                             "decline")
        fourth = s.advance(st, 4)
        job = m.Order(1, cover=True)
        solo = s.deliver(s.issue(fourth, st.seat, job), job, m.Shift(helper_accepts=False))
        self.assertEqual((solo.shop.helper, solo.visits[-1].sale.witness), (0, m.U))

    def test_work_shift_matrix_and_cold_replay(self):
        for cover, keeper, vote_mode, training, notice, ban in product(
                ((), (4,), (5,), BOTH), (s.TIN, s.RO), ("both", "season", "refuse"),
                ("none", "fail", "pass"), (False, True), (False, True)):
            args = (cover, keeper, vote_mode, training, notice, ban)
            scene = play.run(*args)
            self.assertEqual(scene, play.run(*args))
            self.assertEqual(balance(scene.later.shop), (196, 32))
            self.assertEqual(scene.later.shop.cloth, 13 - (training != "none") - (training == "pass"))
            self.assertEqual(scene.later.shop.learned, training == "pass")
            self.assertEqual(arrived(scene.first), "road" if vote_mode == "refuse" else "lane")
            opens = (notice and not ban and vote_mode == "both"
                     and cover in ((4,), BOTH) and (keeper == s.TIN or training == "pass"))
            self.assertEqual(arrived(scene.later), "lane" if opens else "road", args)

    def test_successor_and_own_notice(self):
        st = play.run(BOTH).first
        self.assertRaises(ValueError, s.employ, st, willing=True, appointed=True)
        older = s.advance(st, 11 * 365 + 1)
        self.assertRaises(ValueError, s.employ, older, willing=True, appointed=True, retained=19)
        self.assertRaises(ValueError, s.employ, older, willing=True, appointed=False)
        self.assertRaises(ValueError, s.employ, older, willing=False, appointed=True)
        older = s.read(older, m.PARENT)
        employed = s.employ(older, willing=True, appointed=True)
        self.assertFalse(employed.notice)
        self.assertRaises(ValueError, s.read, employed, m.PARENT)
        self.assertEqual(arrived(s.deliver(employed, m.Order(1))), "road")
        informed = s.read(employed, m.JUN)
        self.assertEqual(arrived(s.deliver(informed, m.Order(1))), "lane")
        self.assertEqual(arrived(s.deliver(informed, m.Order(1, wrap=True))), "decline")
        self.assertEqual(s.lesson(informed, teach=True, study=False, present=True, correct=True),
                         informed)


class Hearing(unittest.TestCase):
    def test_proof_root_and_grants(self):
        st, job = s.Street(), m.Order(0)
        issued = s.issue(st, st.seat, job)
        for cause in ("direct", "identified", "watched"):
            blind = s.deliver(issued, job, m.Shift(**{cause: False}))
            self.assertIsNone(s.observe(blind.visits[-1]))
        st = s.deliver(issued, job)
        pin = s.observe(st.visits[-1])
        speaker = pin.act.sale.witness
        kwargs = dict(public=True, willing=True, word=pin.fact)
        filed = s.file(st, pin, speaker, **kwargs)
        self.assertRaises(ValueError, s.file, filed, pin, speaker, **kwargs)
        self.assertRaises(ValueError, s.file, s.advance(st, 3), pin, speaker, **kwargs)
        for bad in (pin.act.carrier, m.Z, True, float(speaker)):
            self.assertRaises(ValueError, s.file, st, pin, bad, **kwargs)
        for word in (pin.fact ^ 1, pin.fact ^ (1 << 29), pin.fact | s.REVOKED,
                     pin.fact | (203 << 56), pin.fact | (1 << 50), 0, True):
            self.assertRaises(ValueError, s.file, st, pin, speaker,
                              public=True, willing=True, word=word)
        for bad in (replace(pin, root_index=0), replace(pin, fact=pin.fact ^ 1),
                    replace(pin, act=replace(pin.act, day=True))):
            self.assertRaises(ValueError, s.file, st, bad, speaker, **kwargs)
        for field in ("public", "willing"):
            self.assertIs(s.file(st, pin, speaker, **dict(kwargs, **{field: False})), st)

    def test_preflight_full_register_and_aliases(self):
        st = play.trials(BOTH)
        for _ in range(3):
            reading = s.consider(st)
            fake = replace(reading, recommend=tuple(map(float, reading.recommend)))
            self.assertRaises(ValueError, s.sign, st, st.seat, fake, "both")
            pending = s.sign(st, st.seat, reading, "both")
            self.assertRaises(ValueError, s.enact, pending, replace(pending.pending, reading=fake))
            st = s.enact(pending, pending.pending)
            self.assertRaises(ValueError, s.enact, st, pending.pending)
        self.assertRaises(ValueError, s.sign, st, st.seat, s.consider(st), "both")
        self.assertEqual(arrived(s.deliver(s.read(st, m.PARENT), m.Order(1))), "lane")
        self.assertRaises(ValueError, s.register, st, (play.REQUESTS[0],) * 2)
        self.assertRaises(ValueError, s.register, st,
                          tuple(s.Petition(100 + i, 17, 1, 1) for i in range(13)))

    def test_evidence_before_and_after_commit(self):
        st = play.trials(BOTH)
        draft = s.sign(st, st.seat, s.consider(st), "both")
        p0 = st.cases[0].pin
        self.assertRaises(ValueError, s.retract, draft, p0, m.PARENT)
        retired = s.retract(draft, p0, p0.act.sale.witness)
        self.assertIsNone(retired.pending)
        self.assertIs(s.retract(retired, p0, p0.act.sale.witness), retired)
        self.assertRaises(ValueError, s.enact, retired, draft.pending)
        self.assertEqual(s.consider(retired).legal[1], 0)
        for word in (None, p0.fact ^ 1, p0.fact ^ (1 << 29)):
            cases = (replace(st.cases[0], word=word),) + st.cases[1:]
            missing = replace(draft, cases=cases)
            self.assertRaises(s.Pending, s.enact, missing, missing.pending)
            self.assertRaises(s.Pending, s.consider, missing)
        done = s.enact(draft, draft.pending)
        admitted = s.deliver(s.read(done, m.PARENT), m.Order(1))
        withdrawn = s.retract(admitted, p0, p0.act.sale.witness)
        self.assertEqual(withdrawn.visits, admitted.visits)
        self.assertEqual(withdrawn.shop, admitted.shop)
        self.assertEqual(withdrawn.laws, admitted.laws)
        self.assertEqual(s.consider(withdrawn).legal[1], 0)
        self.assertEqual(s.board(withdrawn), s.board(admitted))
        repealed = vote(withdrawn, "repeal")
        self.assertEqual(repealed.visits, admitted.visits)
        self.assertEqual(arrived(s.deliver(repealed, m.Order(1))), "road")

    def test_mixed_profiles_and_final_finding(self):
        st = play.trials(BOTH, extra=True)
        self.assertEqual(len(st.cases), 12)
        self.assertEqual(s.board(vote(st)), ((3, 17), 103, (17,)))
        self.assertRaises(ValueError, s.issue, st, st.seat, m.Order(0))
        st = play.trials(BOTH)
        order = m.Order(1)
        st = s.deliver(s.issue(st, st.seat, order), order, m.Shift(damaged_step=True))
        pin = s.observe(st.visits[-1])
        st = s.file(st, pin, pin.act.sale.witness, public=True, willing=True, word=pin.fact)
        self.assertEqual(s.consider(st).legal, (p.UP[17], p.UP[17]))
        self.assertRaises(ValueError, s.sustain, st, pin, s.TIN, st.seat.scope)
        self.assertRaises(ValueError, s.sustain, st, st.cases[1].pin, s.INSPECTOR, st.seat.scope)
        final = s.sustain(st, pin, s.INSPECTOR, st.seat.scope)
        self.assertEqual(p.objection(*s.docket(final), 17, False), ("finding", 17))
        self.assertEqual(s.board(vote(final)), ((19,), 98, (19,)))
        self.assertEqual(s.consider(final).legal, (p.UP[17] ^ (1 << 17),) * 2)
        self.assertEqual(s.docket(final), s.docket(s.retract(final, pin, pin.act.sale.witness)))
        last = final.cases[-1]
        for proposal in (replace(last.final, available=False), replace(last.final, day=99),
                         replace(last.final, inspector=s.TIN), replace(last.final, pin=st.cases[1].pin)):
            missing = replace(final, cases=final.cases[:-1] + (replace(last, final=proposal),))
            self.assertRaises(s.Pending, s.consider, missing)

    def test_successor_ties_and_scope(self):
        st = play.trials(BOTH)
        reading = s.consider(st)
        draft = s.sign(st, st.seat, reading, "both")
        self.assertEqual(s.register(draft, tuple(reversed(st.petitions))), draft)
        new = s.register(draft, st.petitions[:2])
        self.assertRaises(ValueError, s.enact, new, draft.pending)
        self.assertRaises(ValueError, s.sign, new, new.seat, reading, "both")
        self.assertRaises(ValueError, s.advance, draft, 8)
        self.assertRaises(ValueError, s.deliver, draft, m.Order(1))
        later = replace(st.seat, holder=s.RO, tenure=2)
        succession = s.appoint(draft, later)
        self.assertRaises(ValueError, s.sign, succession, st.seat, reading, "both")
        self.assertRaises(ValueError, s.enact, succession, draft.pending)
        self.assertEqual(s.board(vote(succession)), ((17,), 97, (19,)))
        self.assertEqual(s.board(s.appoint(vote(st), later)), ((17,), 97, (17,)))
        inactive = s.appoint(st, replace(later, competent=False))
        self.assertRaises(ValueError, s.sign, inactive, inactive.seat, s.consider(inactive), "both")
        current = s.read(vote(st), m.PARENT)
        for attr in ("run", "branch", "realm", "district"):
            bad = replace(st.seat.scope, epoch=2, **{attr: 3})
            self.assertRaises(ValueError, s.appoint, current, replace(later, scope=bad))
        changed = s.appoint(current, replace(later, scope=replace(later.scope, polity=7, epoch=2)))
        self.assertFalse(s.board(changed))
        self.assertEqual(s.docket(changed), ((), ()))
        self.assertEqual(arrived(s.deliver(changed, m.Order(1))), "road")
        seasonal = s.read(vote(st, "season"), m.PARENT)
        last = s.advance(seasonal, 96)
        self.assertEqual(arrived(s.deliver(last, m.Order(1))), "lane")
        expired = s.read(s.advance(last, 97), m.PARENT)
        self.assertEqual(arrived(s.deliver(expired, m.Order(1))), "road")


def oracle(legal, jobs):
    """Try every subset of *all* requests, including signed losses and duplicates."""
    vertices = [(x, term) for x, _, _ in jobs for term in (0, 1)]
    best = (0, 0)
    score = 0
    for subset in range(1 << len(vertices)):
        masks = [0, 0]
        for i, (x, term) in enumerate(vertices):
            if subset >> i & 1:
                masks[term] |= p.UP[x]
        masks[0] |= masks[1]
        if masks[0] & ~legal[0] or masks[1] & ~legal[1]:
            continue
        value = sum((near if masks[0] >> x & 1 else 0) + (late if masks[1] >> x & 1 else 0)
                    for x, near, late in jobs)
        if value > score:
            best, score = tuple(masks), value
        elif value == score:
            best = tuple(a & b for a, b in zip(best, masks))
    return best, score


def frame(rows, adverse, slate):
    data = bytearray(128)
    data[:4] = bytes((len(rows), len(adverse), len(slate), 1))
    for i, entry in enumerate(rows):
        pack_into("<IBB", data, 4 + i * 6, *entry)
    data[76:76 + len(adverse)] = bytes(adverse)
    for i, request in enumerate(slate):
        pack_into("<Bbb", data, 88 + i * 3, *request)
    return data


def compare(test, data, expect):
    result = subprocess.run([str(NATIVE), "--cases"], input=data, capture_output=True,
                            check=True, timeout=45)
    test.assertFalse(result.stderr)
    test.assertEqual(len(result.stdout), len(expect))
    for i in range(0, len(expect), 40):
        test.assertEqual(result.stdout[i:i+40], expect[i:i+40], i // 40)


def valid_inputs(count):
    for st in (play.trials(), play.trials(BOTH), play.trials((5,), extra=True),
               play.trials(BOTH, keeper=s.RO), play.trials(extra=True)):
        yield (*s.docket(st), tuple(q.terms(st.seat.holder) for q in st.petitions))
    rng = Random(1831)
    base = ((1, 0, 0), (1, 2, 0), (2, 0, 0), (2, 1, 0), (3, 1, 0), (2**32 - 1, 2, 0))
    for i in range(count):
        if i % 3 == 0:
            rows, harm = base, ()
        else:
            n = rng.randrange(13)
            rows = tuple(sorted((rng.randrange(1, 8), rng.randrange(3),
                                 rng.randrange(64) & rng.randrange(64)) for _ in range(n)))
            harm = tuple(rng.randrange(64) for _ in range(rng.randrange(min(2, 12 - n) + 1)))
        mask = rng.randrange(64) if i % 2 else 63
        jobs = tuple((rng.randrange(64) & mask, rng.randint(-127, 127), rng.randint(-127, 127))
                     for _ in range(rng.randrange(13)))
        yield rows, harm, jobs


class Planning(unittest.TestCase):
    def test_against_literal_masks(self):
        for rows, harm, jobs in valid_inputs(128):
            jobs = jobs[:4]
            legal = p.eligible(rows, harm)
            for x in range(64):
                for i in (0, 1):
                    self.assertEqual(bool((legal[i] >> x) & 1),
                                     not p.objection(rows, harm, x, bool(i)))
            self.assertEqual(p.choose(legal, jobs), oracle(legal, jobs))

    def test_domains_and_precedence(self):
        for bad in ((0, p.ALL), (2, 0), (p.ALL, 1), (-1, 0), (True, False)):
            self.assertRaises(ValueError, p.choose, bad, ())
        for bad in ((64, 0, 0), (0, -128, 0), (0, 1.0, 3), (0, 0, False)):
            self.assertRaises(ValueError, p.choose, (0, 0), (bad,))
        for bad in (((2, 2, 3), (1, 1, 4)), ((0, 1, 1),), ((1, 3, 1),),
                    ((1, 1, 1),) * 12, ((True, 1, 1),)):
            self.assertRaises(ValueError, p.eligible, bad, (63,))
        jobs = ((0, -127, 127),) * 12
        self.assertEqual(p.choose((p.ALL, p.ALL), jobs), ((0, 0), 0))
        self.assertRaises(ValueError, p.choose, (0, 0), jobs + jobs)
        six = play.trials(BOTH)
        self.assertEqual(s.consider(six).score, 8)
        self.assertEqual(s.consider(s.appoint(six, s.Seat(holder=s.RO, tenure=2))).score, 5)

    def test_readback(self):
        data, expect = bytearray(), bytearray()
        for rows, harm, jobs in valid_inputs(2048 if NATIVE else 64):
            valid = p.eligible(rows, harm)
            chosen, score = p.choose(valid, jobs)
            self.assertTrue(p.valid(chosen[0]) and p.valid(chosen[1]))
            self.assertFalse(chosen[1] & ~chosen[0])
            self.assertFalse(any(x & ~allowed for x, allowed in zip(chosen, valid)))
            data += frame(rows, harm, jobs)
            expect += pack("<B3xH2xQQQQ", 1, score, *valid, *chosen)
        for i in range(128):
            invalid = frame((), (), ())
            invalid[i] = 255
            data += invalid
            expect += bytes(40)
        for invalid in (frame(((0, 0, 0),), (), ()), frame((), (64,), ()),
                        frame(((1, 0, 0),) * 12, (63,), ()),
                        frame((), (), ((1, -128, 5),)), frame((), (), ((63, 5, -128),)),
                        frame(((2, 0, 0), (1, 0, 0)), (), ())):
            data += invalid
            expect += bytes(40)
        self.assertEqual(len(data) // 128 * 40, len(expect))
        if NATIVE:
            compare(self, data, expect)
            short = subprocess.run([str(NATIVE), "--cases"], input=bytes(127),
                                   capture_output=True, timeout=10)
            self.assertNotEqual(short.returncode, 0)
            self.assertFalse(short.stdout)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(allow_abbrev=False, add_help=False)
    parser.add_argument("--native", type=Path)
    args, rest = parser.parse_known_args()
    if args.native is not None:
        NATIVE = args.native.resolve(strict=True)
    unittest.main(argv=[sys.argv[0], *rest])
