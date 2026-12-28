"""Recompute timing ledgers and exercise the Apocalypse schedule without device timings."""

from decimal import Decimal as D
from fractions import Fraction
from pathlib import Path
import re
from struct import pack
import unittest

if __package__:
    from .test_m7_coop import ACK, CONTRACT, SOURCE, encode
    from .test_m7_handoff import ACTOR, short_root
    from .test_m7_runtime import Pump, Row, State
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_coop import ACK, CONTRACT, SOURCE, encode
    from test_m7_handoff import ACTOR, short_root
    from test_m7_runtime import Pump, Row, State


DESIGNS = Path(__file__).resolve().parents[1]
CAP = (DESIGNS / "m7-capacity.md").read_text(encoding="utf-8")


def rows(prefix, text=CAP):
    """Find a table by its header and return undecorated data cells."""
    lines = iter(text.splitlines())
    next(line for line in lines if line.startswith("| " + prefix))
    next(lines)  # separator
    result = []
    for line in lines:
        if not line.startswith("|"):
            break
        result.append([c.strip(" `*") for c in line.strip("|").split("|")])
    return result


def numbers(cell):
    return tuple(map(D, re.findall(r"\d+(?:\.\d+)?", cell.replace(",", ""))))


def endpoints(cell):
    values = numbers(cell)
    if not values:
        if cell.strip() != "—":
            raise ValueError(f"Expected a number, range or dash in {cell!r}")
        return D(0), D(0)
    return values[0], values[-1]


class ApocalypseTests(unittest.TestCase):
    """Slot 0 at the authenticated input drain. Only slot 1's X can change."""

    @staticmethod
    def prefix(previous, group, sources):
        data = b"Sapphire/Input/3" + previous + pack("<I", group)
        # All four primaries, generation 1, t=42, zero sequence bases.
        actions = [ACTOR.pack(s + 1, 1, s, 0, 0, x, 0, 0)
                   for s in range(4) if (x := sources[group, s])]
        for c in range(56 + 4 * group, 60 + 4 * group):
            data += pack("<QIB4IB", c, 0, 15, *([c - 42] * 4), len(actions))
            data += b"".join(actions) + bytes(4)  # empty command list
        return short_root(data)

    @staticmethod
    def acknowledged(group, local, acks):
        for ack in acks.values():
            kind, through, root = ACK.unpack(ack)
            if (kind & 15, through, root) != (2, group, local[:16]):
                raise ValueError("prefix conflict")
        return set(acks) == {1, 2, 3}

    def test_ack_requires_all_peers_and_matching_prefix(self):
        root = bytes(range(32))
        acks = dict.fromkeys((1, 2), ACK.pack(2, 17, root[:16]))
        self.assertFalse(self.acknowledged(17, root, acks))
        acks[3] = ACK.pack(2, 17, bytes(16))
        self.assertRaises(ValueError, self.acknowledged, 17, root, acks)

    @staticmethod
    def earliest_ack(group):
        # Time in ms relative to c119, with the full 14-row lead. The last
        # sample must reach each peer and its prefix ACK must come back.
        last_sample = 56 + 4 * group + 3 - 14
        return (last_sample - 119) * Fraction(1000, 60) + 120

    def trace(self, correction, prime, recovery, depth, last_group):
        # Each group has constant axes, so every nine-byte residual tail is zero.
        tape = {(g, s): 32 if s == 1 and g <= 18 else 0
                for g in range(16, 20) for s in range(4)}
        held = (1, 2) if correction else (2, 3)
        # At depth four G17 is entirely new, all three remote sources arrive at C0.
        late = {(g, s): tape[g, s] for g in (16, 17)
                for s in ((1, 2, 3) if depth == 4 and g == 17 else held)}
        available = {k: x for k, x in tape.items() if k[0] <= 17 and k not in late}
        frames = [SOURCE.pack(1, g, 0, 0, 0, *([x, 0, 0] * 4))[:-9] + encode([0] * 9)
                  for (g, s), x in late.items()]
        self.assertEqual(list(map(len, frames)), [17] * (5 if depth == 4 else 4))
        p = Pump(State(steps=119))
        elapsed = agreed = 0
        through = 15
        local = remote = bytes(32)  # stand-in for the same certified lead-in root
        repairs, result = [], []
        for i, dt in enumerate(prime + recovery, -len(prime)):
            elapsed += dt
            funded = 14 + elapsed * 60 // 10**9
            self.assertLessEqual(funded, 32)
            if i < 0:
                self.assertLess(p.paid, depth)  # C0 immediately follows the first full window
            elif i == 0:
                self.assertEqual((p.paid, p.confirmed, p.released), (depth, 0, []))
                self.assertEqual([r.movement for r, _ in p.history[1:]], [0 if correction else 32] * depth)
                available.update(late)  # one drain, one comparison against the frozen log
            if 0 <= i <= last_group - 17:
                # Hold at 18 unless the paced run needs a thirteenth control.
                self.assertGreaterEqual(Fraction(elapsed, 10**6), self.earliest_ack(17 + i))
                while through < 17 + i:
                    through += 1
                    if through >= 18:
                        available.update({(through, s): tape[through, s] for s in range(4)})
                    remote = self.prefix(remote, through, tape)
                    local = self.prefix(local, through, available)
                acks = dict.fromkeys((1, 2, 3), ACK.pack(2, through, remote[:16]))
                self.assertTrue(self.acknowledged(through, local, acks))
                if i == 0:
                    self.assertEqual(sum(map(len, frames + list(acks.values()))), 148 if depth == 4 else 131)
                agreed = 4 * (through - 15)
                self.assertLessEqual(agreed, funded)
            actual = {4 * (g - 16) + j: Row(x) for (g, s), x in available.items()
                      if s == 1 for j in range(1, 5)}
            paid, released = p.paid, len(p.released)
            reserve = min(4, (p.balance + 60 * dt) // 10**9)
            attempts = p.run(dt, actual, agreed)
            replay = [t for t in attempts if t <= paid]
            repairs.extend(replay)
            new, delivered = p.paid - paid, len(p.released) - released
            self.assertLessEqual(len(attempts), 8)
            self.assertLessEqual(len(replay), 8 - reserve)
            self.assertEqual(attempts, replay + list(range(paid + 1, p.paid + 1)))
            self.assertLessEqual(new, reserve)
            self.assertLessEqual(delivered, 4)
            self.assertLessEqual(p.paid - released, 8)  # no borrowing this pump's releases
            self.assertLessEqual(p.paid, max(depth, agreed))
            self.assertGreaterEqual(funded - p.paid, 14)
            self.assertEqual(p.paid * 10**9 + p.balance, 60 * elapsed)
            if i >= 0:
                # Ordered final-input execution, including partially repaired suffixes.
                expected = [(Row(32 if t <= 12 else 0), State(20, 0, 119 + t, 32 * min(t, 12)))
                            for t in range(1, p.confirmed + 1)]
                self.assertEqual(p.history[1:], expected)
                self.assertEqual(p.released, expected[:len(p.released)])
                result.append((len(replay), new, delivered, p.balance // 10**9))
        self.assertEqual(repairs, list(range(1, depth + 1)) if correction else [])
        self.assertEqual(through, last_group)
        self.assertEqual((p.confirmed, len(p.released)), (p.paid, p.paid))
        self.assertLess(p.balance, 10**9)
        return result

    def paired(self, prime, recovery, expected, depth=8):
        paid = depth + sum(row[1] for row in expected)
        last_group = max(18, 15 + (paid + 3) // 4)
        self.assertEqual(self.trace(True, prime, recovery, depth, last_group), expected)
        self.assertEqual(self.trace(False, prime, recovery, depth, last_group), [(0, *r[1:]) for r in expected])

    def test_injected_pulses(self):
        four, short = 66_666_667, 1_000_000
        self.assertEqual(self.earliest_ack(18), Fraction(260, 3))
        self.assertEqual(self.earliest_ack(19), Fraction(460, 3))
        for c2_ns in (2 * four + 3 * short, 2 * four + 2 * short):
            self.assertLess(Fraction(c2_ns, 10**6), self.earliest_ack(19))
        self.paired([four] * 2, [short] * 3, [(8, 0, 4, 0), (0, 0, 4, 0), (0, 0, 0, 0)])
        self.paired([four] * 2, [four, short, short], [(4, 0, 4, 4), (4, 4, 4, 0), (0, 0, 4, 0)])
        self.paired([four], [four, short, short], [(4, 4, 4, 0), (0, 0, 4, 0), (0, 0, 0, 0)], depth=4)
        # Separate G4 run with exactly four new controls and no predictions.
        p = Pump()
        self.assertEqual(p.run(four, dict.fromkeys(range(1, 5), Row(32)), 4), [1, 2, 3, 4])
        self.assertEqual((p.paid, len(p.released), p.balance), (4, 4, 20))

    def test_paced_recovery(self):
        # At 40 Hz the sixth pump earns nine controls in total. Only eight fit.
        for hz, count, expected in (
            (30, 4, [(6, 0, 4, 2), (2, 4, 4, 0), (0, 2, 4, 0), (0, 2, 4, 0)]),
            (40, 6, [(6, 0, 4, 2), (2, 4, 4, 0), (0, 1, 4, 0), (0, 2, 3, 0)]),
            (60, 8, [(7, 0, 4, 1), (1, 2, 4, 0), (0, 1, 3, 0)]),
            (120, 16, [(8, 0, 4, 0), (0, 1, 4, 0), (0, 0, 1, 0)]),
        ):
            with self.subTest(hz=hz):
                times = [(k * 10**9 + hz - 1) // hz for k in range(count + len(expected) + 1)]
                dt = [b - a for a, b in zip(times, times[1:])]
                self.paired(dt[:count], dt[count:], expected)

    def test_undo_pool_preflight(self):
        # One byte pool. A predicted tick needs 10,240 B free for its gameplay log, and a physics delta
        # between two restore points never takes that reservation.
        capacity = int(re.search(
            r"\*\*`([\d,]+)`\*\* `DeltaRingV4` bytes, one first-in, first-out pool",
            CONTRACT,
        )[1].replace(",", ""))
        reserve = int(re.search(r"`([\d,]+) B` free", CONTRACT)[1].replace(",", ""))
        self.assertEqual((capacity, reserve), (81_920, 10_240))
        pools = re.search(r"\| `DeltaRingV4` pool \| ([\d,]+) \| ([\d,]+) \| ([\d,]+) \|", CONTRACT).groups()
        self.assertEqual([int(n.replace(",", "")) for n in pools], [capacity + 262_144, capacity + 262_144, capacity + 1_490_944])
        self.assertIn("min((pool − 10,240 − 7g) / max(1, floor(7 / age)), free − 10,240)", CONTRACT)
        for pool in (capacity, capacity + 262_144, capacity + 1_490_944):
            for game in (0, 874, 2_688, 10_240):
                for age in (1, 2, 3, 4):
                    share = max(1, 7 // age)
                    limit = max(0, pool - reserve - 7 * game) // share
                    # A full window of logs and deltas of the largest size still leaves the reservation.
                    self.assertLessEqual(share * limit + 7 * game + reserve, max(pool, 8 * reserve))
        # Control: without the logs in the formula the window overflows.
        self.assertGreater(7 * ((capacity - reserve) // 7) + 7 * 2_688 + reserve, capacity)
        # Points s ticks apart: with 8 open entries behind the oldest needed point, 9 - s ticks stay open.
        for s, depth in ((1, 8), (2, 7), (3, 6), (4, 5)):
            open_ticks = min(confirmed // s * s + 8 - confirmed for confirmed in range(1, 200))
            self.assertEqual(open_ticks, depth)
        self.assertIn("`9 − s` speculative ticks are always open", CONTRACT)
        for used, free, fits in (
            (7 * reserve, reserve, True),
            (7 * reserve + 1, reserve - 1, False),
            (65_862, capacity - 65_862, True),
        ):
            self.assertEqual(capacity - used, free)
            self.assertEqual(free >= reserve, fits)
        # The restore image of each tier follows from the limits of the simulation, not from a scene:
        # header, one bit and 146 B a body, 204 B a contact of C = P, 1,528 B a character with 16 contacts.
        image = re.search(r"\| Restore image \| ([\d,]+) \| ([\d,]+) \| ([\d,]+) \|", CONTRACT).groups()
        ml, mh, desktop = (int(n.replace(",", "")) for n in image)
        self.assertEqual((ml, mh, desktop), (21 * 16_384, 26 * 16_384, 104 * 16_384))
        bounds = [64 + bodies // 8 + 146 * bodies + 204 * contacts + 16 + 1_528 * characters
                  for bodies, contacts, characters in ((512, 1_024, 24), (768, 1_024, 64), (4_096, 4_096, 128))]
        self.assertEqual(bounds, [320_464, 418_992, 1_629_776])
        for budget, bound in zip((ml, mh, desktop), bounds):
            self.assertGreater(budget - bound, 2_227)  # constraints and vehicles, largest measured joint scene
        self.assertGreater(bounds[0], 5 * 16_384)  # control: the first image was a scene size, not a bound
        # Named owners of the pages beside NetRollbackRingV3: pool extension and image.
        self.assertEqual((16 + 21, 16 + 26, 91 + 104), (37, 42, 195))
        self.assertIn("| Pages beside `NetRollbackRingV3` | 37 | 42 | 195 |", CONTRACT)
        self.assertIn("owns `37` of these pages (`606,208 B`", CAP)
        self.assertEqual((37 * 16_384, 395 - 37, 401 + 42), (606_208, 358, 443))
        self.assertIn("uses `443` of its `768` pages", CAP)
        # Four Jolt patches, and a dense pile among the measured scenes.
        self.assertIn("Four small patches gave `0` of", CONTRACT)
        self.assertIn("| Dense pen: the same 200 crates pressed together (at most 911 pairs), 24 characters | 200 |", CONTRACT)
        # The legacy 74,752 B control stalled on the 8th tick. It is history: the
        # wire design no longer names it, only the acceptance row that tests it does.
        legacy, used, left = 74_752, 65_862, 8_890
        self.assertEqual(legacy - used, left)
        self.assertLess(left, reserve)
        acceptance = (DESIGNS / "m7-acceptance.md").read_text(encoding="utf-8")
        s85 = next(line for line in acceptance.splitlines() if line.startswith("| S85 |"))
        for value in (legacy, used, left):
            self.assertIn(f"{value:,} B", s85)
        self.assertNotIn(f"{legacy:,} B", CONTRACT)

    def test_tail_does_not_waive_strict_tick_maximum(self):
        limit_ns = 1_000_000
        for at_limit in (10, 11):
            ticks = [limit_ns - 1] * (10_000 - at_limit) + [limit_ns] * at_limit
            rank = (999 * len(ticks) + 999) // 1000
            self.assertEqual(rank, 9_990)
            self.assertEqual(ticks[rank - 1] < limit_ns, at_limit == 10)
            self.assertFalse(max(ticks) < limit_ns)


class DisplayLatencyTests(unittest.TestCase):
    """Independent, visible, unpredictable events. One patch per frame. Times in ms."""

    @staticmethod
    def first_photon(available, period, tail, *, included_at_tie=False, repeats=()):
        # A published sample can affect only the first patch that includes it.
        phase = available % period
        cutoff = available if included_at_tie and phase == 0 else available + period - phase
        while cutoff in repeats:  # old image at this slot, change still pending
            cutoff += period
        return cutoff + tail

    def on_time(self, period, ready, tail, deadline, partitions):
        """Exact fraction of uniform onset phases reaching center by deadline."""
        # Split also where onset + input delay crosses the patch cutoff.
        # Within each interval the photon time is constant. Count its eligible
        # length, so uneven subdivisions cannot change the phase distribution.
        edges = sorted({0, period, (-ready) % period, *(p * period for p in partitions)})
        total = 0
        for left, right in zip(edges, edges[1:]):
            photon = self.first_photon(left + ready, period, tail)
            total += max(0, right - max(left, photon - deadline))
        return total / period

    def test_uniform_phase_and_full_interval_center_scan(self):
        # Assume a linear scan at the stated rate, even for QFT. No queue,
        # sensor, render or pixel delay. Test the old endpoints as hypothetical
        # p50 budgets and check that none would cover 95% of phases.
        for mode, fps, scan_hz, median, ceiling, fits in (
            ("DT60 QFT", 60, 120, Fraction(25, 2), "10.92", False),
            ("DT60 native", 60, 60, Fraction(50, 3), "14.87", False),
            ("DT120 QFT", 120, 360, Fraction(50, 9), "5.89", True),
            ("DT120 native", 120, 120, Fraction(25, 3), "8.56", True),
            ("MH60", 60, 120, Fraction(25, 2), "14.41", True),
            ("ML30", 30, 60, Fraction(25), "22.50", False),
            ("ML30", 30, 120, Fraction(125, 6), "13.25", False),
            ("ML30 instantaneous", 30, None, Fraction(50, 3), "13.25", False),
        ):
            with self.subTest(mode=mode, scan_hz=scan_hz):
                period = Fraction(1000, fps)
                center = Fraction(500, scan_hz) if scan_hz else 0
                self.assertEqual(period / 2 + center, median)
                for cuts in ((), (Fraction(1, 8), Fraction(2, 3), Fraction(9, 10))):
                    for percentile in (50, 95, 99):
                        p = Fraction(percentile, 100)
                        self.assertEqual(self.on_time(period, 0, center, p * period + center, cuts), p)
                    share = self.on_time(period, 0, center, Fraction(ceiling), cuts)
                    self.assertEqual(share >= Fraction(1, 2), fits)
                    self.assertLess(share, Fraction(95, 100))

    def test_latency_gate_prices_wait_and_charges_all_other_work(self):
        # Test the new physical caps independently of the historical p50 comparison.
        for fps, scan, allowance in ((60, 120, "10.92"), (60, 60, "14.87"),
                                     (120, 360, "5.89"), (120, 120, "8.56"),
                                     (60, 120, "14.41"), (30, 60, "22.50"), (30, 120, "13.25")):
            period, center = Fraction(1000, fps), Fraction(500, scan)
            budget = Fraction(allowance)
            # Use 250 us input delay, consuming the remaining allowance after scan.
            sensing = Fraction(1, 4)
            processing = budget - center - sensing
            self.assertGreater(processing, 0)
            for q in (Fraction(1, 2), Fraction(95, 100)):
                deadline = q * period + budget
                for slip in (0, Fraction(1, 10**6)):
                    share = self.on_time(period, sensing, processing + center + slip, deadline, ())
                    self.assertEqual(share, q - slip / period)
                    self.assertEqual(share >= q, slip == 0)

    def test_cutoff_sequence_and_missed_present(self):
        period = Fraction(1000, 30)
        tail = Fraction(3, 2) + Fraction(500, 60)
        ns = Fraction(1, 10**6)
        photon = period + tail
        # Equal clock readings can straddle acquisition of the display prefix.
        # D11 fixed controls have their own strictly exclusive deadline.
        for included in (False, True):
            for offset in (-ns, 0, ns):
                changed = self.first_photon(period + offset, period, tail, included_at_tie=included)
                caught = offset < 0 or (offset == 0 and included)
                self.assertEqual(changed, photon if caught else photon + period)
        # A repeated image at the intended slot cannot reveal the turn.
        # The next successful patch still includes the turn.
        onset = period - Fraction(1, 4) - ns
        available = onset + Fraction(1, 4)
        for misses in range(3):
            repeats = tuple(period * i for i in range(1, misses + 1))
            actual = self.first_photon(available, period, tail, repeats=repeats)
            self.assertEqual(actual - onset, Fraction(1, 4) + ns + tail + misses * period)

    def test_presence_nonpreemptible_queue_and_last_line(self):
        scan = Fraction(1000, 60)
        ns = Fraction(1, 10**6)
        limit = 40 - 2 * scan
        phase = Fraction("6.800")

        def latency(until_scan, queued, work=0, response=0):
            # Put the next exclusive cutoff at time zero and charge from
            # interruption, even when the first scan shows the old image.
            ready = queued + work - until_scan
            return until_scan + self.first_photon(ready, scan, scan + response)

        self.assertEqual(latency(phase, 7), Fraction(602, 15))  # 40.133... ms
        self.assertEqual(latency(phase, phase), latency(phase, 7))
        self.assertEqual(latency(phase, phase - ns), phase + scan)
        self.assertEqual(latency(limit, limit), 40)  # tie fails both strict tests
        # Bound queueing by preempting other work. The adversarial phase
        # coincides with readiness. Charge redraw and pixel response too.
        work, response = Fraction(1, 2), Fraction(1, 4)
        for slip in (-ns, 0, ns):
            queue = limit - work - response + slip
            worst = queue + work
            phases = (0, phase, worst - ns, worst, worst + ns, scan - ns)
            peak = max(latency(t, queue, work, response) for t in phases)
            self.assertEqual(peak, 40 + slip)
            self.assertEqual(peak < 40, slip < 0)

    def test_nonzero_input_and_display_delays(self):
        # Synthetic MH60 on a full 120 Hz scan. Hold onset-to-availability
        # fixed at 0.25 ms, then vary the cutoff-to-scan delay by 0.25 ms.
        period = Fraction(1000, 60)
        ready = Fraction(1, 4)
        for lead, median, fits in (("1.50", "14.25", True), ("1.75", "14.50", False)):
            tail = Fraction(lead) + Fraction(500, 120)
            for cuts in ((), (Fraction(1, 7), Fraction(99, 100))):
                self.assertEqual(self.on_time(period, ready, tail, Fraction(median), cuts), Fraction(1, 2))
                share = self.on_time(period, ready, tail, Fraction("14.41"), cuts)
                self.assertEqual(share >= Fraction(1, 2), fits)

    def test_latest_report_age_omits_most_phases(self):
        # Repeat the same trial once per 8 kHz report phase over three ML30
        # frames. Each isolated change is immediately available and persists.
        period, center = Fraction(1000, 30), Fraction(500, 60)
        delays, latest = [], {}
        for i in range(800):
            report = Fraction(i, 8)
            photon = self.first_photon(report, period, center)
            delays.append(photon - report)
            latest[photon] = report
        ages = sorted(photon - report for photon, report in latest.items())
        self.assertEqual(ages, [center + Fraction(i, 24) for i in (1, 2, 3)])
        self.assertEqual(ages[1], Fraction(101, 12))
        self.assertEqual(sorted(delays)[399], 25)  # nearest-rank p50 of all reports


class TimingTests(unittest.TestCase):
    def test_pacing_counts_scheduled_presents(self):
        acceptance = (DESIGNS / "m7-acceptance.md").read_text(encoding="utf-8")
        s22 = next(line for line in acceptance.splitlines() if line.startswith("| S22 |"))
        self.assertIn("300,000 scheduled presents", s22)
        self.assertIn("unused VBlanks", s22)
        for fps in (30, 40, 60, 120):
            minutes, seconds = divmod(300_000 // fps, 60)
            duration = f"{minutes} min" + (f" {seconds} s" if seconds else "")
            self.assertIn(f"`{duration}` at {fps} fps", CAP)
        self.assertIn(f"{30 * 60 * 60:,} scheduled presents", CAP)
        for number in (11, 43):
            source = next((DESIGNS / "subsystems").glob(f"*/m7-d{number}-*.md"))
            self.assertNotRegex(source.read_text(encoding="utf-8"), r"(?i)missed vblanks")

    def test_mobile_power_projections(self):
        source = next((DESIGNS / "subsystems").glob("*/m7-d43-*.md")).read_text(encoding="utf-8")
        detail = rows("Mobile Sustained Profile", source)
        mobile = rows("Mobile profile")
        self.assertEqual(len(mobile), 3)
        self.assertEqual(len(detail), 3)
        for summary, profile in zip(mobile, detail):
            android_cell, apple_cell = summary[1].split(" / ")
            for index, cell in ((1, android_cell), (2, apple_cell)):
                watts, = numbers(profile[index])
                hours = round(D("15.4") / (watts + D("1.10")), 2)
                self.assertEqual(numbers(profile[-1])[index - 1], hours)
                # The device name between W and h may include digits.
                self.assertEqual(endpoints(cell), (watts, hours))
        # Closed 38 C + 0.35 W solar-shedded steady energy balance (R_sa = 2.6 C/W, 1.45 W non-SoC floor).
        # ML is a hypothesis range with its own limit, MH one point. The skin target is 43.85 C.
        for row_idx, powers, skins in ((0, (D("0.560"),), (D("43.23"),)),
                                       (2, (D("0.45"), D("0.75"), D("0.80")),
                                        (D("42.94"), D("43.72"), D("43.85")))):
            for p_soc, expected_t in zip(powers, skins):
                t_skin = round(D("38.0") + D("2.6") * (p_soc + D("1.45")), 2)
                self.assertEqual(t_skin, expected_t)
                self.assertLessEqual(t_skin, D("43.85"))
                self.assertIn(str(p_soc), source)
                self.assertIn(str(expected_t), source)
            shown = (powers + skins if row_idx == 0 else powers[:2] + skins[:2])
            self.assertEqual(tuple(numbers(mobile[row_idx][2])[:len(shown)]), shown)
            self.assertIn("43.85 °C", mobile[row_idx][3])
        self.assertIn("[H]", mobile[2][2])
        self.assertIn("0.80 W", mobile[2][2])
        acceptance = (DESIGNS / "m7-acceptance.md").read_text(encoding="utf-8")
        for prefix in ("| S98 |", "| 60 |"):
            rule = next(line for line in acceptance.splitlines() if line.startswith(prefix))
            self.assertRegex(rule, r"≤\s*43\.85 °C")
            self.assertIn("0 s > 45.0 °C", rule)

    def test_editor_and_presence_worst_latch_phase(self):
        period = Fraction(1000, 30)
        scan = Fraction(1000, 60)
        # Top-to-bottom 60 Hz scan, one ms after the last eligible cutoff.
        self.assertGreater(period - 1 + scan / 2, 40)
        self.assertEqual(40 - 2 * scan, Fraction(20, 3))
        self.assertEqual(period + scan / 2, Fraction(125, 3))
        self.assertEqual(200 - period, Fraction(500, 3))
        recook = Fraction(1697, 10)
        self.assertLess(recook, 180)
        self.assertGreater(recook + period - 1, 200)
        for value in ("41⅔ ms", "6⅔ ms", "166⅔ ms", "203.033 ms"):
            self.assertIn(value, CAP)

    def test_fixed_steps(self):
        steps = rows("# | Fixed-step workload")
        self.assertEqual([int(r[0]) for r in steps], list(range(1, 21)))
        catchup = []
        for rid, _, floor, world, sf, s2, s3, extra, total, four, spare in steps:
            with self.subTest(row=rid):
                self.assertGreater(D(world), D(floor))
                base = sum(map(D, (world, sf, s2, extra)))
                computed = tuple(base + value for value in numbers(s3))
                self.assertEqual(len(computed), 3)
                self.assertEqual(numbers(total), computed)
                late = computed[2]
                hard = D(1500 if 11 <= int(rid) <= 15 else 1000)
                self.assertLess(late, hard)
                self.assertEqual(numbers(spare), (hard * D("0.85") - late, hard - late))
                catchup.append(4 * late / 1000)
                self.assertEqual(D(four), round(catchup[-1], 3))
        lo, hi = min(catchup), max(catchup)
        self.assertLess(hi, 4)
        self.assertIn(f"{lo:.5f}–{hi:.5f} ms", CAP)
        self.assertIn(f"{4 - hi:.5f}–{4 - lo:.5f} ms", CAP)
        budgets = rows("Budget domain")
        for start, stop, tier in ((0, 10, 0), (10, 15, 1), (15, 20, 0)):
            late = [numbers(row[8])[-1] for row in steps[start:stop]]
            self.assertIn(f"{min(late):.2f}–{max(late):.2f}", budgets[tier][-1])

    def test_hi9_only_credits_proven_displacements(self):
        frame = rows("Unified GPU Frame")
        base = D(frame[6][1])
        dispatch, gi, planar, net = numbers(frame[7][0].split("net ")[1].replace("GI1", "GI"))
        self.assertEqual(dispatch - gi - planar, net)
        limit = D("4.5")
        acceptance = (DESIGNS / "m7-acceptance.md").read_text(encoding="utf-8")
        scenario = next(line for line in acceptance.splitlines() if line.startswith("| S83 |"))
        self.assertIn(f"≤{limit} ms", scenario)
        for remove_gi in (False, True):
            for remove_planar in (False, True):
                cost = base + dispatch - remove_gi * gi - remove_planar * planar
                self.assertIn(f"{cost} ms", CAP)
                self.assertEqual(cost <= limit, remove_gi or remove_planar)
        adverse = base + dispatch
        self.assertIn(f"{adverse} ms", scenario)
        self.assertIn(f"{(adverse - limit) * 1000:.1f} µs", CAP)
        self.assertEqual(numbers(frame[7][1])[0], base + net)

    def test_face_fallback_requires_full_layout_reflection(self):
        face = next((DESIGNS / "subsystems").glob("*/m7-d6-*.md")).read_text(encoding="utf-8")
        row = next(line for line in face.splitlines() if line.startswith("| Group 0 rebase &"))
        ceilings = [int(v) for v in re.findall(r"(\d+)/16", row.split("|")[2])]
        self.assertEqual(ceilings, [14, 9])
        for limit in ceilings:
            self.assertGreater(16 - 1, limit)
            self.assertEqual([n - 1 <= limit for n in (15, 10)], [limit == 14, True])
        self.assertIn("removing one view leaves `15/16`", row)

    def test_comfort_limits(self):
        budgets = rows("Budget domain")
        for _, comfort, hard, _ in budgets[:2]:
            self.assertIn("<", hard)
            self.assertEqual(numbers(comfort)[0], numbers(hard)[0] * D("0.85"))
        _, comfort, hard, _ = budgets[2]
        comfort_nums = numbers(comfort)
        self.assertEqual(comfort_nums[1], numbers(hard)[-1] * 17 // 20)
        self.assertEqual(comfort_nums[2], round(comfort_nums[1] / D("1e6"), 2))
        for _, comfort, hard, _ in budgets[3:5]:
            self.assertEqual(numbers(comfort)[-1], numbers(hard)[-1] * 17 // 20)
            self.assertEqual(numbers(comfort)[1], numbers(comfort)[-1] * 16384)
        for _, comfort, hard, _ in budgets[5:7]:
            a, b, mib_a, mib_b = numbers(comfort)
            self.assertEqual((a, b), tuple(p * 17 // 20 for p in numbers(hard)[:2]))
            self.assertEqual((a, b), (mib_a * 64, mib_b * 64))

    def test_replay(self):
        steps = rows("# | Fixed-step workload")
        replay = rows("`NW2` (")
        self.assertEqual(len(replay), 2)
        restore = D("54.60")
        for rid, elision, row in zip((18, 19), (D("12.0"), D("16.8")), replay):
            initial, _, late = numbers(steps[rid - 1][8])
            baseline = 4 * initial - elision
            all_late = 4 * late - elision
            one_irq = restore + baseline + late - initial
            self.assertEqual(tuple(numbers(c)[0] for c in row[1:]),
                             (baseline, all_late, one_irq, restore + all_late))
            self.assertIn(f"{4 * late + restore + all_late:,.2f}", CAP)
            if rid == 18:
                self.assertLessEqual(one_irq, 880)
                self.assertGreater(restore + all_late, 880)
            else:
                self.assertLess(all_late, 1000)
                self.assertGreater(one_irq, 1000)

    def test_gpu(self):
        passes = rows("GPU pass ceiling")
        frame = rows("Unified GPU Frame")
        self.assertEqual(len(passes), 14)
        d39 = next((DESIGNS / "subsystems").glob("*/m7-d39-*.md")).read_text(encoding="utf-8")
        detail = rows("GPU Workstream", d39)
        added = numbers(frame[6][0].split("Portal")[-1])
        self.assertEqual(len(added), 4)
        work_sums, barriers_list, core_list = [], [], []
        self.assertIn("Inter-pass barriers", passes[-2][0])
        self.assertIn("Ground decals inside opaque", passes[-1][0])
        for tier in range(4):
            i = tier + 1
            # Rows 0..11 are core work (+ separate DH L34 on row 11); row 12 is explicit inter-pass
            # barriers/resolves/DoF; row 13 is nested ground decals inside opaque.
            cells = [endpoints(r[-1].split("`")[0].strip().split(" / ")[tier])
                     for r in passes]
            l34 = endpoints(passes[-3][-1].split("+")[-1]) if tier == 0 else (D(0), D(0))
            for side in range(2):
                core = endpoints(frame[0][i])[side]
                work_sum = sum(c[side] for c in cells[:12]) + l34[side]
                barrier = cells[12][side]
                self.assertEqual(work_sum + barrier, core)
                work_sums.append(work_sum)
                barriers_list.append(barrier)
                core_list.append(core)
                self.assertEqual(core, endpoints(detail[0][i])[side])
                delta = sum(endpoints(r[i])[side] for r in detail[1:12])
                for group, indices in enumerate(((1, 2), (3, 4, 5, 7), (6, 8, 9, 10, 11)), 1):
                    self.assertEqual(endpoints(frame[group][i])[side],
                                     sum(endpoints(detail[k][i])[side] for k in indices))
                self.assertEqual(delta, endpoints(frame[4][i])[side])
                self.assertEqual(core + delta, endpoints(frame[5][i])[side])
            self.assertEqual(endpoints(frame[5][i])[1] + added[tier], D(frame[6][i]))
        self.assertIn(" / ".join(f"{a:f}–{b:f}" for a, b in zip(work_sums[::2], work_sums[1::2])), CAP)
        self.assertIn(" / ".join(f"{a:.3f}–{b:.3f}" for a, b in zip(barriers_list[::2], barriers_list[1::2])), CAP)
        self.assertIn(" / ".join(f"{a:f}–{b:f}" for a, b in zip(core_list[::2], core_list[1::2])), CAP)
        self.assertEqual(D(frame[6][1]) + D("0.720") - D("0.040") - D("0.076"),
                         numbers(frame[7][1])[0])

    def test_concurrent_modes_and_mixer(self):
        fixed = rows("CPU per 60 Hz tick")
        group = rows("Added time per nominal displayed frame (ms)")
        other = rows("Added time per nominal displayed frame unless")
        modes = rows("Mode & included charges")
        cadence = next(line for line in CAP.splitlines() if line.startswith("- **Audio cadence."))
        quanta = numbers(cadence.split("Budget ")[1].split("µs")[0])
        self.assertEqual(quanta, tuple(map(D, ("22.4", "25.6", "32.0", "20.8"))))
        for i, ticks in enumerate((1, 1, 1, 2), start=1):
            zone, world, _, nav, cut, cg, so, ws = (D(r[i]) for r in fixed[:8])
            ai = nav + cut
            full, typical = numbers(other[0][i])
            wl, wl_gpu = numbers(other[1][i])
            bi, bi_gpu = numbers(other[2][i])
            ak = D(other[4][i])
            vx, vx_gpu = numbers(other[5][i])
            ui, mixer = numbers(other[6][i])
            quantum = quanta[i - 1]
            self.assertEqual(mixer, quantum * 48000 / 256 / 1000 / 60 * ticks)
            self.assertEqual(sum(D(r[i]) for r in group[1:5]), D(group[5][i]))
            self.assertEqual(D(group[7][i]) + D(group[8][i]), D(group[9][i]))
            focal = D(group[5 if i == 4 else 6][i])
            focal_gpu = D(group[9 if i == 4 else 10][i])
            storm = world + ai + cg + so
            expected = [
                ((zone + ai) * ticks + ak + vx, vx_gpu + typical + ui),
                ((storm + ws) * ticks + wl + ak, wl_gpu + typical + ui),
                (so * ticks + focal + ak + (D("0.02") if i == 1 else 0),
                 focal_gpu + full + ui + (D("0.10") if i == 1 else 0)),
                (storm * ticks + ak + bi, bi_gpu + full + ui),
            ]
            self.assertEqual([numbers(r[i]) for r in modes], expected)


if __name__ == "__main__":
    unittest.main()
