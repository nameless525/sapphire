"""AK16 restore at a dispatched hold. Scalar witnesses only, no engine or scanout."""
from fractions import Fraction as F
from itertools import product
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import m7_recovery as timing, test_m7_recovery_projection as motion
    from .test_m7_physics_queue import Binding
    from .test_m7_tissue_visibility import Ramp, LIMIT
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_recovery as timing
    import test_m7_recovery_projection as motion
    from test_m7_physics_queue import Binding
    from test_m7_tissue_visibility import Ramp, LIMIT


class Trial(NamedTuple):
    generation: int
    revision: int
    item: int
    cut: bool
    retiring: bool
    shown: int  # prior visible blend in fifteenths, supplied separately by this view


OPTIONS = ((1, 2), (0, 1), (19, 20), (False, True), (False, True), (0, 4))
TRIALS = tuple(Trial(*values) for values in product(*OPTIONS))
LIVE, OLD = (4, 9), (4, 8)  # one fixed child path on a reused slot
APPROACH = tuple(map(motion.crossing, range(2)))
LANDING = motion.crossing(2)._replace(support=(7, 2, 1))


def approach(key):
    # Only in this closed fixture do three integers determine all earlier
    # measurements. The templates, transforms and segment order are fixed.
    gen, rev, item = key
    for sample in APPROACH:
        _, mass, point = sample.load[0]
        yield sample._replace(support=(7, gen, rev), load=((item, mass, point),))


def uninterrupted(t):
    """Independent reductions and explicit expected transitions in owner order."""
    samples = (*approach(t[:3]), LANDING._replace(cut=t.cut))
    _, prior, post = motion.exhaustive(samples, motion.Work())
    parts = tuple((k, m) for k, m, _ in samples[1].body + samples[1].load)
    first = (timing.State(3, expires=5), samples[1].support, samples[1].normal, parts, prior, t.cut,
             Binding(LIVE, OLD if t.retiring else None, 0), F(4, 15))
    events = (("removed", OLD),) if t.retiring else ()
    update = (timing.State(4, 0, accepted=(5, 3, 8)), post, Binding(LIVE, LIVE, 0),
              events + (("added", LIVE),), F(5, 15), F(5-t.shown, 30))
    return first, update


def restore(trials, *, reuse):
    """Stage the first read and one positive update of every branch independently."""
    work = motion.Work()
    last = None
    probes = 0
    results = []
    book = timing.capture()
    for t in trials:
        if (type(t) is not Trial or len(t) != len(OPTIONS) or
                any(type(v) is not type(opts[0]) or v not in opts for v, opts in zip(t, OPTIONS))):
            raise ValueError("invalid restore input or missing display evidence")
        key = t[:3]
        probes += int(reuse and last is not None)
        if not reuse or key != last:
            prior = None
            for sample in approach(key):
                prior = motion.observe(sample, prior, work)
            last = key

        # Control 3 queued the press. Control 4 dispatched it during hitstop.
        held = book.at(3, 8, 5)
        contact = Binding(LIVE, OLD if t.retiring else None, 0)
        contact, events = contact.rotate(advances=False, touching=True)
        if events:
            raise ValueError("contact retired on hold")
        ramp = Ramp(tick=4)
        first = (held, prior[0].support, prior[0].normal, prior[1], prior[2], t.cut, contact, ramp.sample())

        # No contact, action, view or derived suffix is part of the reuse table.
        accepted = timing.advance(held, 5, 1, False, 8)
        readings = motion.observe(LANDING._replace(cut=t.cut), prior, work)[2]
        current, events = contact.rotate(advances=True, touching=True)
        blend = ramp.advance(1, (5,)).sample()
        delta_mm = abs(blend - F(t.shown, 15)) * LIMIT
        results.append((first, (accepted, readings, current, events, blend, delta_mm)))
    return results, work.frames, work.visits, probes


class RecoveryCut(unittest.TestCase):
    def test_every_first_read_and_update_match_uninterrupted(self):
        expected = [uninterrupted(t) for t in TRIALS]
        self.assertEqual(len(set(expected)), 64)
        for reuse, costs in ((False, (192, 3840, 0)), (True, (80, 1600, 63))):
            actual, *work = restore(TRIALS, reuse=reuse)
            self.assertEqual(actual, expected)
            self.assertEqual(tuple(work), costs)
        # Interleaving the same trials defeats a one-entry cache.
        scattered = sorted(TRIALS, key=lambda t: t[3:])
        actual, *work = restore(scattered, reuse=True)
        self.assertEqual(actual, [uninterrupted(t) for t in scattered])
        self.assertEqual(work, [192, 3840, 63])

    def test_equal_acceptance_cannot_select_a_physical_suffix(self):
        base = Trial(2, 1, 19, False, False, 4)
        changed = (base._replace(generation=1), base._replace(revision=0),
                   base._replace(item=20), base._replace(cut=True),
                   base._replace(retiring=True), base._replace(shown=0))
        rows = restore((base, *changed), reuse=True)[0]
        first, update = rows[0]
        for read, post in rows[1:]:
            self.assertEqual((first[0], update[0]), (read[0], post[0]))
            self.assertNotEqual(post, update)
        for channel in update[1]:
            self.assertEqual((channel.momentum, channel.change), ((0, -342, 0), (0, 0, 0)))
        for _, post in rows[1:5]:
            for channel in post[1]:
                self.assertEqual((channel.momentum, channel.change), ((), ()))
        self.assertEqual(rows[5][1][3], (("removed", OLD), ("added", LIVE)))
        self.assertEqual(rows[5][1][2], update[2])  # equal final cache hides the removal
        self.assertEqual(rows[6][0], first)  # identical checkpoint, different visible history
        self.assertEqual((update[-1], rows[6][1][-1]), (F(1, 30), F(1, 6)))

    def test_invalid_alias_or_missing_witness_even_after_a_hit(self):
        t = TRIALS[0]
        for bad in (t._replace(generation=True), t._replace(item=19.0),
                    t._replace(cut=0), t._replace(shown=None)):
            with self.assertRaises(ValueError):
                restore((t, t, bad), reuse=True)


def restore_direct(trials):
    """Promoted BodyMoments + direct 8-slot bit-indexed approach table (0 key comparisons).

    The 2×2×2 closed approach domain maps directly onto slot
    ((generation - 1) << 2) | (revision << 1) | (item - 19) in [0..7],
    eliminating all approach-key comparisons while BodyMoments separates
    the 19 immutable body parts across all 3 ticks.
    """
    slots = [None] * 8
    results = []
    book, work = timing.capture(), motion.Work()
    pool = EvidencePool()
    bodies = BodyMoments(flat=True)
    for t in trials:
        if (type(t) is not Trial or len(t) != len(OPTIONS) or
                any(type(v) is not type(opts[0]) or v not in opts for v, opts in zip(t, OPTIONS))):
            raise ValueError("invalid restore input or missing display evidence")
        slot = ((t.generation - 1) << 2) | (t.revision << 1) | (t.item - 19)
        prior = slots[slot]
        if prior is None:
            for sample in approach(t[:3]):
                prior = bodies.observe(sample, prior, work)
            prior = motion.seal_checkpoint(prior, None)
            prior = (prior[0], pool.retain(pool.masses, t.item - OPTIONS[2][0], prior[1]),
                     pool.retain(pool.approach, 0, prior[2]))
            slots[slot] = prior

        held = book.at(3, 8, 5)
        contact = Binding(LIVE, OLD if t.retiring else None, 0)
        contact, events = contact.rotate(advances=False, touching=True)
        if events:
            raise ValueError("contact retired on hold")
        ramp = Ramp(tick=4)
        saved_hold, witness, sample = pool.retain(pool.hold, t.retiring, (held, contact, ramp.sample()))
        first = (saved_hold, prior[0].support, prior[0].normal, prior[1], prior[2], t.cut, witness, sample)
        accepted = timing.advance(held, 5, 1, False, 8)
        readings = bodies.observe(LANDING._replace(cut=t.cut), prior, work)[2]
        current, events = contact.rotate(advances=True, touching=True)
        blend = ramp.advance(1, (5,)).sample()
        delta_mm = abs(blend - F(t.shown, 15)) * LIMIT
        has_momentum = bool(readings[0].momentum)
        readings = pool.retain(pool.landing, has_momentum, readings)
        update = (accepted, readings, current, events, blend, delta_mm)
        u_slot = 4 * has_momentum + 2 * t.retiring + bool(t.shown)
        update = pool.retain(pool.update, u_slot, update)
        results.append((first, update))
    return results, work.frames, work.visits, 0


def comparison_rows():
    expected = {t: uninterrupted(t) for t in TRIALS}
    scattered = sorted(TRIALS, key=lambda t: t[3:])
    for label, order in (("grouped", TRIALS), ("interleaved", scattered)):
        direct, _, visits, probes = restore(order, reuse=False)
        cached, _, reused_visits, reused_probes = restore_direct(order)
        if direct != [expected[t] for t in order] or cached != direct:
            raise AssertionError("restore differs from uninterrupted playback")
        yield ("D3 " + label + " recovery", "part visits", visits, reused_visits,
               f"64 {label} restores with promoted BodyMoments + direct 8-slot bit-indexed table (0 approach key checks). "
               "Replays every landing, contact and display update with exact oracle parity.")
        if label == "interleaved":
            yield ("D3 interleaved recovery lookups", "approach key checks", probes, reused_probes,
                   "Direct 8-slot bit-indexed approach table ((gen-1)<<2 | rev<<1 | (item-19)) eliminates all approach key comparisons.")


def benchmark():
    from statistics import median
    from time import process_time_ns
    for rows in (TRIALS, sorted(TRIALS, key=lambda t: t[3:])):
        expected = [uninterrupted(t) for t in rows]
        times = {False: [], True: []}
        costs = {}
        for i in range(14):
            for reuse in (bool(i % 2), not bool(i % 2)):
                start = process_time_ns()
                results, frames, parts, probes = restore(rows, reuse=reuse)
                elapsed = process_time_ns() - start
                costs[reuse] = frames, parts, probes
                if results != expected:
                    raise ValueError("restore disagrees with uninterrupted trial")
                del results
                if i >= 2:
                    times[reuse].append(elapsed / 1e6)
        print("frames, parts, probes", costs[False], costs[True],
              "median CPU ms independent / reuse", median(times[False]), median(times[True]))


def add_part(moment, mass, point):
    return (moment[0] + mass*point[0], moment[1] + mass*point[1], moment[2] + mass*point[2])


class BodyMoments:
    """One exact world-space body reduction per tick of this three-crossing trial."""
    def __init__(self, *, flat=False):
        self.flat = flat
        self.slots = [None] * 3
        self.probes = self.hits = 0

    def observe(self, s, prior, work):
        previous, masses, readings = prior or (None, None, ())
        keys = motion.validate(s, previous, work, None)
        if s.tick >= len(self.slots):
            raise ValueError("outside restore trial")
        same = keys == masses
        continuous = same and not s.cut and s.support == previous.support
        entry = self.slots[s.tick]
        self.probes += entry is not None
        key = s.body
        if self.flat:
            # A validated int or reduced Fraction has a unique pair of ints.
            # Build an exact private snapshot before the source can advance.
            key = []
            for part, mass, (x, y, z) in s.body:
                key.extend((part, mass.numerator, mass.denominator, x.numerator, x.denominator,
                            y.numerator, y.denominator, z.numerator, z.denominator))
        if entry is not None and key == entry[0]:
            self.hits += 1
            _, total, moment = entry
        else:
            # Detach even nested rationals. A changed point on a reused source
            # tuple must compare unequal to the evidence behind this reduction.
            def freeze(x):
                return x if type(x) is int else F(x)

            body = key if self.flat else tuple(
                (k, freeze(m), tuple(map(freeze, point))) for k, m, point in s.body)
            total = readings[0].mass if same else F(0)
            moment = (0, 0, 0)
            for _, mass, point in s.body:
                if not same:
                    total += mass
                    work.mass_adds += 1
                moment = add_part(moment, mass, point)
            work.visits += len(s.body)
            self.slots[s.tick] = body, total, moment

        # Continue in source order through every payload. A body hit says
        # nothing about the placement, the mass binding or either history.
        row = []
        for i, parts in enumerate(((), s.load)):
            for _, mass, point in parts:
                moment = add_part(moment, mass, point)
                work.visits += 1
                if not same:
                    total += mass
                    work.mass_adds += 1
            if same:
                total = readings[i].mass
            offset = (moment[0]/total - s.origin[0], moment[1]/total - s.origin[1],
                      moment[2]/total - s.origin[2])
            x, y, z = s.basis
            center = motion.dot(x, offset), motion.dot(y, offset), motion.dot(z, offset)
            work.projections += 1
            p = dp = ()
            if continuous:
                last = readings[i]
                scale = 60*total
                a, b, c = last.center
                p = scale*(center[0]-a), scale*(center[1]-b), scale*(center[2]-c)
                work.momenta += 1
                if last.momentum:
                    a, b, c = last.momentum
                    dp = p[0]-a, p[1]-b, p[2]-c
                    work.changes += 1
            # This trial measures weighted parts and projections. A validated
            # positive Y normal needs no scalar dot product for the height.
            height = center[1] if s.normal == motion.Y else motion.dot(center, s.normal)
            row.append(motion.Reading(total, center, height, p, dp))
        state = s, keys, tuple(row)
        # The next crossing also reads the previous normal and ordered masses.
        # A source reusing a rational in either must not rewrite that history.
        if s.tick + 1 < len(self.slots) and (any(type(m) is F for _, m in keys)
                                            or any(type(x) is F for x in s.normal)):
            return motion.seal_checkpoint(state, None)
        return state


class RestoreCost(NamedTuple):
    frames: int
    visits: int
    lookups: int
    endpoints: int
    body_checks: int
    body_hits: int


class EvidencePool:
    """Value storage for a private, read-only offline result. Never predicts a transition."""
    __slots__ = ("masses", "approach", "hold", "landing", "update")

    def __init__(self):
        self.masses = [None] * 2
        self.approach = [None]
        self.hold = [None] * 2
        self.landing = [None] * 2
        self.update = [None] * 8

    @staticmethod
    def retain(rows, slot, value):
        # The slot is only a hint. Collisions replace that entry without
        # changing previously emitted results or accepting a partial match.
        if rows[slot] == value:
            return rows[slot]
        rows[slot] = value
        return value


def restore_indexed(trials, *, moments, compact=False):
    """Bounded only by the closed fixture's 2 × 2 × 2 typed approach keys."""
    endpoints, results = {}, []
    book, work = timing.capture(), motion.Work()
    pool = EvidencePool() if compact else None
    bodies = BodyMoments(flat=compact) if moments else None
    measure = bodies.observe if bodies else motion.observe
    for t in trials:
        if (type(t) is not Trial or len(t) != len(OPTIONS) or
                any(type(v) is not type(opts[0]) or v not in opts for v, opts in zip(t, OPTIONS))):
            raise ValueError("invalid restore input or missing display evidence")
        key = t[:3]
        prior = endpoints.get(key)
        if prior is None:
            for sample in approach(key):
                prior = measure(sample, prior, work)
            prior = motion.seal_checkpoint(prior, None)
            if pool:
                prior = (prior[0], pool.retain(pool.masses, t.item - OPTIONS[2][0], prior[1]),
                         pool.retain(pool.approach, 0, prior[2]))
            endpoints[key] = prior

        held = book.at(3, 8, 5)
        contact = Binding(LIVE, OLD if t.retiring else None, 0)
        contact, events = contact.rotate(advances=False, touching=True)
        if events:
            raise ValueError("contact retired on hold")
        ramp = Ramp(tick=4)
        saved_hold, witness, sample = held, contact, ramp.sample()
        if pool:
            saved_hold, witness, sample = pool.retain(pool.hold, t.retiring, (held, contact, sample))
        first = (saved_hold, prior[0].support, prior[0].normal, prior[1], prior[2], t.cut, witness, sample)
        accepted = timing.advance(held, 5, 1, False, 8)
        readings = measure(LANDING._replace(cut=t.cut), prior, work)[2]
        current, events = contact.rotate(advances=True, touching=True)
        blend = ramp.advance(1, (5,)).sample()
        delta_mm = abs(blend - F(t.shown, 15)) * LIMIT
        if pool:
            has_momentum = bool(readings[0].momentum)
            readings = pool.retain(pool.landing, has_momentum, readings)
        update = (accepted, readings, current, events, blend, delta_mm)
        if pool:
            slot = 4 * has_momentum + 2 * t.retiring + bool(t.shown)
            update = pool.retain(pool.update, slot, update)
        results.append((first, update))
    return results, RestoreCost(work.frames, work.visits, len(results), len(endpoints),
                                bodies.probes if bodies else 0, bodies.hits if bodies else 0)


class IndexedRecovery(unittest.TestCase):
    def test_same_reads_updates_and_costs_in_both_orders(self):
        for order in (TRIALS, sorted(TRIALS, key=lambda t: t[3:])):
            expected = [uninterrupted(t) for t in order]
            for moments, cost in ((False, (80, 1600, 64, 8, 0, 0)), (True, (80, 137, 64, 8, 77, 77))):
                actual, measured = restore_indexed(iter(order), moments=moments)
                self.assertEqual(actual, expected)
                self.assertEqual(measured, cost)

    def test_compact_storage_after_selection_and_full_comparison(self):
        from random import Random
        shuffled = list(TRIALS)
        Random(7016).shuffle(shuffled)
        for order in (TRIALS, sorted(TRIALS, key=lambda t: t[3:]), TRIALS[::8], TRIALS[::-1],
                      shuffled + shuffled[::-1], ()):
            expected = [uninterrupted(t) for t in order]
            for moments in (False, True):
                actual, cost = restore_indexed(iter(order), moments=moments, compact=True)
                self.assertEqual(actual, expected)
                self.assertEqual(cost, restore_indexed(order, moments=moments)[1])
                self.assertEqual(len({id(update) for _, update in actual}), len({u for _, u in expected}))
                self.assertEqual(len({id(update[1]) for _, update in actual}),
                                 len({u[1] for _, u in expected}))
        with self.assertRaises(ValueError):
            restore_indexed((*TRIALS, TRIALS[-1]._replace(shown=False)), moments=True, compact=True)
        pool = EvidencePool()
        old = uninterrupted(TRIALS[0])[1]
        for i in range(len(old)):
            change = old[:i] + (None,) + old[i+1:]
            self.assertIs(pool.retain(pool.update, 0, old), old)
            self.assertIs(pool.retain(pool.update, 0, change), change)
            self.assertIs(pool.retain(pool.update, 0, old), old)

    def test_recorded_cut_trials_and_table_agree(self):
        import json
        from statistics import median
        here = Path(__file__).resolve().parent
        report = json.loads((here / "recovery_cut_arm64.json").read_bytes())
        path = here.parent / "subsystems/01-character-and-physics/m7-d3-physical-response.md"
        table = path.read_text(encoding="utf-8").split('<a id="compact-restore"></a>')[1]
        groups = {"one restore": (1, "One restore"), "unique keys": (8, "Eight keys once"),
                  "two per key": (16, "16 grouped"), "four per key": (32, "32 grouped"),
                  "grouped": (64, "64 grouped"), "interleaved": (64, "64 interleaved")}
        modes = ("direct", "adjacent", "indexed", "moments", "compact")
        self.assertEqual(set(report["cases"]), set(groups))
        for group, (count, title) in groups.items():
            case = report["cases"][group]
            self.assertEqual(case["trials"], count)
            self.assertEqual(set(case["arms"]), set(modes))
            cells = [title]
            for mode in modes:
                arm = case["arms"][mode]
                times, peaks = arm["cpu_ns"], arm["peak_traced_B"]
                self.assertEqual((len(times), len(peaks)), (15, 5))
                self.assertTrue(all(type(v) is int and v > 0 for v in times + peaks))
                cells.append(f"{median(times)/1e6:.3f} / {max(peaks):,}")
            self.assertIn("| " + " | ".join(cells) + " |", table.splitlines())

    def test_flat_body_preserves_exact_rationals_and_late_misses(self):
        bodies, work = BodyMoments(flat=True), motion.Work()
        sample = APPROACH[0]
        point = F(9, 10)
        part, mass, (_, y, z) = sample.body[-1]
        changed = sample._replace(body=(*sample.body[:-1], (part, mass, (point, y, z))))
        for x in (9, 11, 11, 13):
            point._numerator = x
            expected = motion.exhaustive((changed,), motion.Work())[0]
            self.assertEqual(bodies.observe(changed, None, work)[2], expected)
        self.assertEqual((bodies.probes, bodies.hits), (3, 1))
        point._denominator = 0
        with self.assertRaises(ValueError):
            bodies.observe(changed, None, work)

    def test_no_repeated_approach_and_late_bad_input(self):
        order = TRIALS[::8]
        expected = [uninterrupted(t) for t in order]
        for moments, cost in ((False, (24, 480, 8, 8, 0, 0)), (True, (24, 81, 8, 8, 21, 21))):
            rows, measured = restore_indexed(order, moments=moments)
            self.assertEqual(rows, expected)
            self.assertEqual(measured, cost)
        t = order[0]
        for bad in (t._replace(generation=True), t._replace(item=19.0),
                    t._replace(cut=0), t._replace(shown=None),
                    tuple.__new__(Trial, t[:-1]), tuple.__new__(Trial, (*t, 0))):
            for moments in (False, True):
                with self.assertRaises(ValueError):
                    restore_indexed((*order, t, bad), moments=moments)
                with self.assertRaises(ValueError):
                    restore((*order, t, bad), reuse=moments)

    def test_reused_mass_cannot_change_history_or_poison_next_hit(self):
        for flat in (False, True):
            with self.subTest(flat=flat):
                self._check_history(flat)

    def _check_history(self, flat):
        def segment(s, mass):
            k, _, p = s.body[-1]
            return s._replace(body=s.body[:-1]+((k, mass, p),))

        bodies, work = BodyMoments(flat=flat), motion.Work()
        a, b = APPROACH
        mass = F(3)
        prior = bodies.observe(segment(a, mass), None, work)
        mass._numerator = 4
        expected = motion.exhaustive((a, segment(b, 4)), motion.Work())[1]
        self.assertEqual(bodies.observe(segment(b, mass), prior, work)[2], expected)
        prior = bodies.observe(a, None, work)
        self.assertEqual(bodies.observe(segment(b, 4), prior, work)[2], expected)
        self.assertEqual((bodies.hits, expected[0].mass), (2, 58))
        self.assertFalse(any(reading.momentum for reading in expected))

        normal = F(1)
        prior = bodies.observe(a._replace(normal=(0, normal, 0)), None, work)
        normal._numerator = -1
        with self.assertRaisesRegex(ValueError, "changed landing normal"):
            bodies.observe(b._replace(normal=(0, normal, 0)), prior, work)

    def test_last_part_changes_and_source_reuse(self):
        for flat in (False, True):
            with self.subTest(flat=flat):
                self._last_part_changes_and_source_reuse(flat)

    def _last_part_changes_and_source_reuse(self, flat):
        bodies, work, direct = BodyMoments(flat=flat), motion.Work(), motion.Work()
        x = F(1, 131)
        samples = []
        for s in (*APPROACH, LANDING):
            k, mass, (_, y, z) = s.body[-1]
            samples.append(s._replace(body=s.body[:-1] + ((k, mass, (x, y, z)),)))
        for n in range(1, 128, 2):
            x._numerator = n
            prior = reference = None
            for s, expected in zip(samples, motion.exhaustive(samples, motion.Work())):
                reference = motion.observe(s, reference, direct)
                prior = bodies.observe(s, prior, work)
                self.assertEqual(reference[2], expected)
                self.assertEqual(prior[2], expected)
        self.assertEqual(work.visits, direct.visits)
        self.assertEqual((work.frames, work.visits, bodies.probes, bodies.hits), (192, 3840, 189, 0))
        bad = samples[0]._replace(body=((False, *samples[0].body[0][1:]), *samples[0].body[1:]))
        with self.assertRaises(ValueError):
            bodies.observe(bad, None, work)

    def test_same_body_still_uses_current_placement_load_and_history(self):
        for flat in (False, True):
            with self.subTest(flat=flat):
                self._same_body_still_uses_current_placement_load_and_history(flat)

    def _same_body_still_uses_current_placement_load_and_history(self, flat):
        bodies, work = BodyMoments(flat=flat), motion.Work()
        landing = LANDING._replace(support=APPROACH[-1].support)
        for s in (landing, landing._replace(origin=(9, 1, 8), basis=motion.BASES[1]),
                  landing._replace(load=()), landing._replace(load=((19, 19, (8, 1, 4)),)),
                  landing._replace(load=landing.load + ((20, F(7, 3), (0, 4, 8)),)),
                  landing._replace(cut=True, normal=(F(4, 5), F(-3, 5), 0)),
                  landing._replace(cut=True)):
            samples = (*APPROACH, s)
            prior = None
            for sample, expected in zip(samples, motion.exhaustive(samples, motion.Work())):
                prior = bodies.observe(sample, prior, work)
                self.assertEqual(prior[2], expected)
        self.assertEqual((work.projections, bodies.hits), (42, 18))


def benchmark_indexed(as_json=False):
    import gc
    import platform
    import json
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    if tracemalloc.is_tracing():
        raise RuntimeError("run without an active allocation trace")
    report = {"python": platform.python_implementation() + " " + platform.python_version(),
              "platform": platform.system(), "arch": platform.machine(), "cases": {}}
    for name, rows in (("grouped", TRIALS), ("interleaved", sorted(TRIALS, key=lambda t: t[3:])),
                       ("unique keys", TRIALS[::8]), ("two per key", TRIALS[::4]),
                       ("four per key", TRIALS[::2]), ("one restore", TRIALS[:1])):
        summary = report["cases"][name] = {"trials": len(rows), "arms": {}}
        expected = [uninterrupted(t) for t in rows]
        modes = (("direct", lambda: restore(rows, reuse=False)),
                 ("adjacent", lambda: restore(rows, reuse=True)),
                 ("indexed", lambda: restore_indexed(rows, moments=False)),
                 ("moments", lambda: restore_indexed(rows, moments=True)),
                 ("compact", lambda: restore_indexed(rows, moments=True, compact=True)))
        times = {label: [] for label, _ in modes}
        for i in range(4*len(modes)):
            start = i % len(modes)
            for label, run in modes[start:] + modes[:start]:
                gc.collect()
                begin = process_time_ns()
                result = run()
                elapsed = process_time_ns() - begin
                if result[0] != expected:
                    raise AssertionError((name, label))
                del result
                if i >= len(modes):
                    times[label].append(elapsed)
        peaks = {label: [] for label, _ in modes}
        for start in range(len(modes)):
            for label, run in modes[start:] + modes[:start]:
                gc.collect()
                tracemalloc.start()
                try:
                    result = run()
                    peak = tracemalloc.get_traced_memory()[1]
                finally:
                    tracemalloc.stop()
                if result[0] != expected:
                    raise AssertionError((name, label))
                peaks[label].append(peak)
                del result
        for label, _ in modes:
            summary["arms"][label] = {"cpu_ns": times[label], "peak_traced_B": peaks[label]}
            if not as_json:
                print(name, label, "median CPU ms", round(median(times[label]) / 1e6, 3),
                      "max peak traced bytes", max(peaks[label]))
    if as_json:
        print(json.dumps(report, indent=2))


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    elif sys.argv[1:] in (["--benchmark-indexed"], ["--benchmark-indexed", "--json"]):
        benchmark_indexed(as_json=sys.argv[-1] == "--json")
    else:
        unittest.main()
