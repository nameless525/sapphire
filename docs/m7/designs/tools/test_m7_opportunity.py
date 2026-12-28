"""M7 Ward Guide, one owner. Check opportunity before issuing a timed profile."""
from dataclasses import replace
from fractions import Fraction
from itertools import product
from pathlib import Path
from random import Random
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

TOOLS = Path(__file__).resolve().parent
if __package__:
    from .opportunity import audit as a, phase as f
    from . import test_m7_decision_wire as wire
    from .test_m7_narrative_capture import Session, OPEN, LIT
else:
    if sys.flags.isolated:
        sys.path.append(str(TOOLS))
    from opportunity import audit as a, phase as f
    import test_m7_decision_wire as wire
    from test_m7_narrative_capture import Session, OPEN, LIT


def schedules():
    return tuple(a.Schedule(d, g, (0,) * p) for d, g, p in product(
        range(18), range(9), range(4))) + (a.Schedule(correction=True),)


def services(noise, quiet=0, ack=2000):
    return tuple(f.Service(h, noise, ack_us=(0, ack), quiet_polls=quiet)
                 for h in range(30, 241))


def scalar_polls(s, q120, clock=0):
    """Tick the poll clock. No inverse, residue reduction or service recurrence."""
    previous = (clock + q120 - 120 * (s.quiet_polls + 1) * 10**6) // (120 * s.hz)
    dirty = s.noise + 2
    focus = None
    i = 0
    while dirty:
        now = (clock + q120 + 120 * i * 10**6) // (120 * s.hz)
        if now - previous >= 66667:
            previous = now
            if focus is None:
                focus = i
            dirty -= min(16, dirty)
            if not dirty:
                return focus, i
        i += 1


def scalar_cut(s, phase):
    i = max(s.caption_poll, scalar_polls(s, phase.q120, phase.clock)[1])
    t = Fraction(phase.q120 + 120 * i * 10**6 + sum(phase[1:4]), 120 * s.hz)
    j = 1
    while Fraction(j * 10**6, 60) <= t:
        j += 1
    return j


def native():
    """Append one test module to the unmodified Ops crate in memory."""
    rustc = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
    with TemporaryDirectory() as tmp:
        exe = Path(tmp) / "probe"
        src = (TOOLS / "ops_studio_core_v2.rs").read_bytes()
        src += b'\n#[path="opportunity/probe.rs"] mod probe;\n'
        subprocess.run([rustc, "--edition=2021", "-D", "warnings", "-C", "overflow-checks=yes",
                        "--test", "-", "-o", str(exe)], input=src, cwd=TOOLS, check=True, timeout=120)
        data = subprocess.check_output([str(exe), "--exact", "probe::opportunity_probe",
                                        "--nocapture"], timeout=60)
        return data.decode().splitlines()


class Phases(unittest.TestCase):
    def test_native_focus_caption_and_correction(self):
        actual = [line for line in native() if line.startswith(("batch ", "caption ", "poll "))]
        expected = [f"batch {f.BATCH_US}"]
        for line in (a.OLD, a.GO, a.STOP, a.BELL):
            expected.append(f"caption {len(line.text.encode())} {line.stored} {line.advance} {line.text}")
        for hz in (30, 59, 60, 90, 120, 144, 165, 225, 240):
            for r, noise, quiet in product(range(hz), (0, 14, 15, 30, 46), (0, 1, 2, 5, 6)):
                focus, decline = f.Service(hz, noise, quiet_polls=quiet).polls(r)
                expected.append(f"poll {hz} {r} {noise} {quiet} {focus} {decline}")
        self.assertEqual(actual, expected)

    def test_every_frequency_and_residue(self):
        rng = Random(53)
        for hz in range(30, 241):
            s = f.Service(hz, rng.randrange(47), rng.randrange(9), (1, 9_000), rng.randrange(17))
            for r in range(hz):
                q = r + hz * rng.randrange((10**6 - r) // hz + 1)
                frac = 0 if q == 10**6 else rng.randrange(120)
                self.assertEqual(s.polls(r), scalar_polls(s, q * 120 + frac))
            for delay in (0, 8):
                for j, phase in f.reachable(s, delay).items():
                    self.assertEqual(j, scalar_cut(s, phase))
                    self.assertLessEqual(phase.response, delay * 2 * hz * 10**6)

    def test_full_million_integer_cells_without_residue_reduction(self):
        # All integer parts of q. Direct event scan for 17 labels at 59 Hz,
        # taking both ends of each sub-microsecond cell and the strict age.
        s = f.Service(59, noise=15, ack_us=(0, 2000))
        observed = set()
        for q in range(1_000_001):
            _, last = scalar_polls(s, 120 * q)
            lo = 60 * (q + last * 10**6)
            hi = 60 * (min(q + 1, 10**6) + last * 10**6 + 59 * 2000) + 59 * 10**6
            observed.update(range(1 + lo // 59_000_000, 2 + (hi - 1) // 59_000_000))
        self.assertEqual(set(f.reachable(s, 0)), observed)

    def test_exclusive_and_noncoincident(self):
        for hz, target in ((30, 114), (60, 113), (120, 112)):
            s = f.Service(hz)
            stamp = f.Phase(120 * 10**6, 0, 0, 0)
            self.assertEqual(107 + stamp.cut(s), target)
            # Reader held after eligibility. A late sealed command can be
            # refused, whereas a released timeout may prevent even sealing it.
            session = Session()
            session.through(106)
            session.capture(target - 108 + 8)
            session.report(True)
            session.capture()
            session.through(target + 8)
            self.assertEqual(session.menu.events, [(119, None)])
            self.assertEqual(session.outcomes, [(target + 8, "refuse")])
        # First poll at 7000 1/3 us. Last batch at -1333 us. The changed
        # focus arrives at 73667 us. Neither release nor report ties a cutoff.
        s = f.Service(120)
        actual = f.Phase(840040 * 120, 10_000 * 120 * 120, 0, 0)
        self.assertEqual(scalar_cut(s, actual), 6)
        self.assertEqual(actual.cut(s), 6)
        age = 5 * 240 * 10**6 - 73667 * 120 * 120
        self.assertEqual([actual._replace(age=age + d).cut(s) for d in (-1, 0, 1)], [5, 6, 6])

    def test_quiet_bound_without_moving_deadline(self):
        limits = []
        for quiet in range(7):
            limits.append(min(f.acknowledgment_limit(s, 4) for s in services(14, quiet, 0)))
        self.assertEqual(limits[-2:], [Fraction(0), Fraction(12500, 3)])
        self.assertTrue(all(v < 2000 for v in limits[:-1]))
        for quiet, noise, ack, ok in ((5, 14, 2000, False), (6, 14, 4166, True),
                                      (6, 14, 4167, False), (6, 15, 0, False)):
            r = a.envelope((a.Schedule(),), services(noise, quiet, ack))
            self.assertEqual(r.passes, ok)
        self.assertFalse(a.review(service=f.Service(30, quiet_polls=6, caption_poll=2)).passes)


class Decisions(unittest.TestCase):
    def replay(self, clock, slot, choice, offer):
        """Differential against Lead, Session, Menu and Ward's real pending bank.

        For correction compare with an independent confirmed-only replay. It
        pays 104..107 on pump 11 and 108..111 on 12, same release both times.
        """
        schedule = clock.schedule
        rates = {101 + i: r for i, r in enumerate(schedule.rates)}
        if schedule.correction:
            rates[104] = 0
        s = Session(schedule.delay)
        deadline = offer.deadline(schedule.delay)
        s.menu.deadline = deadline
        settlements = []
        advance = s.menu.step

        def step(*edges, **kwargs):
            results = advance(*edges, **kwargs)
            if "commit" in results:
                settlements.append(s.menu.gameplay)
            return results

        s.menu.step = step
        change = schedule.change
        fired = None
        hit = slot.row is not None and (deadline is None or slot.gameplay <= deadline)
        for p, expected in enumerate(clock.pumps, 1):
            if change and len(s.rows) + OPEN == change[0]:
                if change[1] < s.clock.delay:
                    s.clock.lower_delay(change[1])
                else:
                    s.clock.delay = change[1]
                change = ()
            if p == clock.release + slot.cut:
                self.assertEqual(fired, p - slot.cut)
                # Map the owner's one fresh native press to the durable ID.
                s.buttons = tuple(x for x in s.buttons if x.choice == choice)
                s.report(True)
            s.capture(active=len(s.rows) >= s.clock.paid + s.clock.delay,
                      credit=p not in schedule.stopped)
            gap = schedule.gap
            if schedule.correction and 4 <= len(s.rows) < 12:
                gap = len(s.rows) - 4
            s.pump(gap=gap, release=p not in schedule.hold, rates=rates)
            self.assertEqual(len(s.rows), expected.captured)
            self.assertEqual(s.clock.paid - len(s.receipts), expected.released)
            if not schedule.correction:
                self.assertEqual(s.clock.paid, expected.paid)
            if s.buttons and fired is None:
                fired = p
            if p >= clock.release + slot.cut and (s.menu.events or slot.row is None):
                break
        sealed = [OPEN + i for i, edge in enumerate(s.rows) if edge]
        if hit:
            self.assertEqual(sealed, [slot.row])
            self.assertEqual(s.outcomes, [(slot.settle, "commit")])
            self.assertEqual(settlements, [slot.gameplay])
            self.assertEqual(s.menu.events, [(slot.settle, LIT if choice == a.LIGHT else None)])
        else:
            self.assertFalse(any(out == "commit" for _, out in s.outcomes))
            if slot.row is None:
                self.assertEqual(sealed, [])
            else:
                self.assertEqual(s.menu.events[0][1], None)
        self.assertEqual(s.menu.ward_lit, hit and choice == a.LIGHT)

    def test_649_schedules_and_minimal_remedies(self):
        cases = schedules()
        self.assertEqual(len(cases), 649)
        for noise, duration, expiry in ((14, 25, 143), (15, 31, 149)):
            screens = services(noise)
            proposal = a.Offer(duration, expiry)
            r = a.envelope(cases, screens, proposal)
            self.assertTrue(r.passes)
            self.assertEqual((r.minimum_duration, r.earliest_expiry), (duration, expiry))
            early = a.envelope(cases, screens, replace(proposal, duration=duration - 1))
            self.assertEqual(early.passed, 648)
            self.assertFalse(a.envelope((r.last,), screens, replace(proposal, expires=expiry-1)).passes)
            critical, failed = early.example
            self.assertEqual(critical, r.critical)
            self.assertEqual(critical, a.Schedule(0, 8, (0, 0)))
            worst = failed.witnesses[-1]
            self.assertEqual(worst.reason, "timeout")
            self.assertEqual(scalar_cut(worst.service, worst.phase), worst.slot.cut)
            self.replay(a.Timeline(critical), worst.slot, a.LEAVE, replace(proposal, duration=duration-1))
            for i, schedule in enumerate(cases):
                clock = a.Timeline(schedule)
                last = clock.slot(worst.slot.cut)
                self.replay(clock, last, (a.LEAVE, a.LIGHT)[i % 2], proposal)

    def test_mixed_schedules_against_confirmed_execution(self):
        rng = Random(323)
        checked = 0
        for _ in range(512):
            d = rng.randrange(18)
            next_d = (d + rng.randrange(1, 18)) % 18
            boundary = 100 + 4 * rng.randint(max(1, (d + 3) // 4), 12)
            schedule = a.Schedule(
                d, rng.randrange(13), tuple(rng.choice((0, 1, 20)) for _ in range(40)),
                tuple(sorted(rng.sample(range(1, 50), 10))),
                tuple(sorted(rng.sample(range(1, 50), 5))),
                (boundary, next_d) if rng.randrange(3) else ())
            try:
                clock = a.Timeline(schedule)
                slot = clock.slot(rng.randint(1, 20))
            except f.Unknown as error:
                self.assertIn(str(error), ("refill with existing debt", "row horizon"))
                continue
            self.replay(clock, slot, a.LEAVE, a.Offer(None))
            checked += 1
        self.assertGreater(checked, 250)

    def test_all_cuts_after_correction_hold_and_change(self):
        corrected = a.Timeline(a.Schedule(correction=True))
        self.assertEqual((corrected.eligible, corrected.unsealed, corrected.release), (107, 112, 11))
        self.assertEqual(sum(p.attempts for p in corrected.pumps) - corrected.pumps[-1].paid, 6)
        self.assertEqual(corrected.pumps[10].attempts, 7)
        self.assertEqual(corrected.pumps[10].released, 8)
        for schedule in (corrected.schedule, a.Schedule(hold=tuple(range(7, 14))),
                         a.Schedule(change=(104, 17)), a.Schedule(change=(108, 4)),
                         a.Schedule(delay=17, change=(124, 1)), a.Schedule(stopped=(16,))):
            report = a.review(schedule)
            self.assertFalse(report.passes)
            for slot in report.attempts:
                self.replay(a.Timeline(schedule), slot, a.LEAVE, a.Offer())
                self.replay(a.Timeline(schedule), slot, a.LIGHT, a.Offer(None))
        self.assertEqual(a.review(a.Schedule(change=(104, 17))).minimum_duration, 28)

    def test_extra_delivery_is_not_spent_twice_or_lost(self):
        base = a.review(offer=a.Offer(duration=12))
        self.assertTrue(base.passes)
        disjoint = a.review(offer=a.Offer(duration=12, delivery=8))
        self.assertEqual(disjoint.minimum_duration, 20)
        self.assertEqual([x.reason for x in disjoint.witnesses], ["delivery"])
        self.assertTrue(a.review(offer=a.Offer(duration=20, delivery=8)).passes)

    def test_interior_hole_has_no_duration_repair(self):
        report = a.review(a.Schedule(stopped=(16,)), offer=a.Offer(None))
        self.assertTrue(all(slot.row for slot in report.first))
        self.assertTrue(all(slot.row for slot in report.attempts[-3:]))
        failed, = report.witnesses
        self.assertEqual((failed.reason, failed.slot.cut), ("capture", 9))
        self.assertEqual(scalar_cut(failed.service, failed.phase), 9)
        self.assertIsNone(report.minimum_duration)
        self.assertFalse(report.passes)

    def test_protected_expiry_is_separate_from_timeout_and_decline(self):
        slow = a.Schedule(rates=(20,) * 7 + (0,) * 12 + (1,) * 20)
        clock = a.Timeline(slow)
        for expiry in (138, 139, 140):
            r = a.review(slow, offer=a.Offer(expires=expiry))
            self.assertEqual((r.minimum_duration, r.earliest_expiry), (7, 140))
            self.assertEqual(r.passes, expiry == 140)
            for slot in r.attempts:
                self.assertEqual((slot.settle, slot.gameplay), (139, 108))
                self.replay(clock, slot, a.LEAVE, a.Offer())
                # Separate H12 fixture. Two fresh authorized decisions are
                # premises. A dialogue press cannot construct either one.
                scope = wire.SCOPE._replace(armed_control=106, expires_control=expiry)
                pair = tuple(d._replace(scope=scope, received_control=slot.row) for d in (wire.A, wire.B))
                bank = wire.Bank(capacity=2)
                image = bank.seal(wire.LIVE, enumerate(pair))
                if expiry <= 139:
                    with self.assertRaisesRegex(ValueError, "control window"):
                        bank.read(image, bank, 0, pair[0], wire.LIVE, now=expiry)
                else:
                    for i, d in enumerate(pair):
                        self.assertEqual(bank.read(image, bank, i, d, wire.LIVE, now=139), d)
                self.assertEqual(wire.commit(wire.LIVE, scope, pair, now=139) is not None, expiry == 140)
                for variants in (pair[:1], pair[1:]):
                    self.assertIsNone(wire.commit(wire.LIVE, scope, variants, now=139))
                self.assertIsNone(wire.commit(wire.LIVE, scope, pair, now=139, withdrawn=True))

    def test_missing_evidence_and_exit_stay_failures_untimed(self):
        good = a.review(offer=a.Offer(None))
        self.assertTrue(good.passes)
        self.assertEqual(dict(good.actions), {a.GO.text: a.LIGHT, a.STOP.text: a.LEAVE})
        for screen, flaw in ((a.Screen(old_lines=46), "detached bytes"),
                             (a.Screen(width_px=643), "advance"),
                             (a.Screen(decline=False), "no neutral Leave"),
                             (a.Screen(generic=True), "indistinguishable signs")):
            result = a.review(screen=screen, offer=a.Offer(None))
            self.assertEqual(result.screen_faults, (flaw,))
            self.assertEqual(result.actions, ())
            self.assertIsNone(result.minimum_duration)
            self.assertFalse(result.passes)

    def test_fail_closed(self):
        for run in (lambda: f.Service(ack_us=None), lambda: f.Service(True),
                    lambda: f.Service(ack_us=(0, 250001)), lambda: f.Service(quiet_polls=-1),
                    lambda: a.Schedule(True), lambda: a.Schedule(rates=(True,)),
                    lambda: a.Schedule(change=(105, 4)), lambda: a.Schedule(stopped=(2, 2)),
                    lambda: a.Schedule(correction=True, delay=2),
                    lambda: a.review(a.Schedule(rates=(0,) * 160)),
                    lambda: a.review(a.Schedule(rates=(20,) * 6 + (0,) * 154)),
                    lambda: a.review(offer=a.Offer(duration=65527)),
                    lambda: a.review(offer=a.Offer(expires=True)),
                    lambda: a.review(offer=a.Offer(response=0)),
                    lambda: a.envelope((), (f.Service(),)),
                    lambda: a.envelope((a.Schedule(),), ()),
                    lambda: a.envelope((a.Schedule(),) * 1025, (f.Service(),)),
                    lambda: a.envelope((a.Schedule(),), (f.Service(),) * 769)):
            self.assertRaises(f.Unknown, run)


def report(measure=False):
    import json
    from dataclasses import asdict
    from time import perf_counter
    import tracemalloc

    cases = schedules()
    data = {"schedules": len(cases), "rates": 211, "profiles": []}
    for noise in (14, 15):
        screens = services(noise)
        t = perf_counter()
        limit = a.envelope(cases, screens)
        elapsed = perf_counter() - t
        plan = a.Offer(limit.minimum_duration, limit.earliest_expiry)
        check = a.envelope(cases, screens, plan)
        if not check.passes:
            raise AssertionError("proposed thresholds do not suffice")
        broken = a.envelope(cases, screens, replace(plan, duration=plan.duration - 1))
        schedule, review = broken.example
        case = review.witnesses[-1]
        item = dict(changes=noise + 2, duration=plan.duration, conditional_expiry=plan.expires,
                    passed_one_short=broken.passed, schedule=asdict(schedule),
                    witness=dict(reason=case.reason, slot=case.slot._asdict(),
                                 service=asdict(case.service), phase=case.phase._asdict()))
        if measure:
            tracemalloc.start()
            traced = a.envelope(cases, screens)
            item["peak_traced_bytes"] = tracemalloc.get_traced_memory()[1]
            tracemalloc.stop()
            if limit != traced:
                raise AssertionError("inconsistent envelope")
            item["seconds"] = elapsed
        data["profiles"].append(item)
    data["base_max_ack_us_by_quiet_polls"] = [
        str(min(f.acknowledgment_limit(s, 4) for s in services(14, k, 0))) for k in range(7)]
    print(json.dumps(data, indent=2))


if __name__ == "__main__":
    if sys.argv[1:] in (["--measure"], ["--report"]):
        report(sys.argv[1] == "--measure")
    else:
        unittest.main()
