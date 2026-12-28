"""Offline S44/S47 arithmetic and replay spans. These do not execute a soak."""
from fractions import Fraction
import re
import unittest

if __package__:
    from .test_m7_handoff import ARCH, D40, LIMIT, MAX64, ROOT, Control, Reader, batch, rotate
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_handoff import ARCH, D40, LIMIT, MAX64, ROOT, Control, Reader, batch, rotate


DAY = 24 * 3600
HZ = 60
WORD = 1 << 32
# Standard days -> minimum solo segments, zero-base co-op rollovers, co-op segments.
RUNS = {30: (180, 0, 180), 1000: (6000, 1, 6001),
        3650: (21900, 4, 21904), 14600: (87600, 17, 87617)}


def subsystem(number):
    path, = ROOT.glob(f"subsystems/*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8").replace("`", "").replace(",", "")


def epochs(total, lead, bases):
    """Maximal D40 spans. Only startup has neutral rows. Rekey to zero bases."""
    room = WORD - max(bases)
    if lead > room:
        raise ValueError("neutral prefix exceeds sequence space")
    span = lead + (room - lead) // 4 * 4
    if not span:
        raise ValueError("no complete group")
    yield min(total, span), False
    for offset in range(span, total, WORD):
        yield min(total - offset, WORD), True


class HorizonTests(unittest.TestCase):
    def test_planning_ledger(self):
        doc = (ROOT / "m7-acceptance.md").read_text(encoding="utf-8")
        section = doc.split("#### Long-horizon", 1)[1].split("\n###", 1)[0]
        self.assertRegex(section, rf"\b{HZ} Hz\b")
        self.assertRegex(section, r"\b365 days\b")
        table = [line.strip("|").split("|") for line in section.splitlines()
                 if line.startswith("|")]
        self.assertRegex(table[0][2], r"\b8 B\b")
        self.assertRegex(table[0][3], r"\b200 µs\b")
        self.assertIn(f"{LIMIT:,}", section)
        observed = []
        for row in table[2:]:
            fixture, controls, storage, serial = [cell.strip().replace(",", "") for cell in row]
            amount, unit = re.search(r"(\d+) (days|years)\b", fixture).groups()
            days = int(amount) * (365 if unit == "years" else 1)
            observed.append(days)
            self.assertTrue(fixture.startswith("S44" if unit == "days" else "S47"))
            ticks = days * DAY * HZ
            self.assertEqual(int(controls), ticks)
            self.assertEqual(storage, f"{8 * ticks} B")
            self.assertEqual(Fraction(serial), Fraction(ticks * 200, DAY * 10**6))
        self.assertCountEqual(observed, RUNS.keys())

    def check_rotation(self, origin, spans, expected):
        # Verify exact splits by absolute index, without allocating control rows.
        stop = origin + sum(length for length, _ in spans)
        parts = iter(rotate(origin, spans))
        count = 0
        for length, _ in spans:
            end = origin + length
            while origin < end:
                width = min(LIMIT, end - origin)
                self.assertEqual(next(parts), (origin, width, origin + width == stop))
                count += 1
                origin += width
        self.assertIsNone(next(parts, None))
        self.assertEqual(count, expected)

    def test_continuous_runs_and_sequence_cuts(self):
        example = re.search(r"c0\s*[−-]\s*t\D+(\d+)\D+(\d+).*?(0x[\da-f]+).*?(0x[\da-f]+)",
                            D40.lower())
        leads = tuple(map(int, example.groups()[:2]))
        self.assertEqual(leads, (14, 17))
        for days, (solo, cuts, coop) in RUNS.items():
            total = days * DAY * HZ
            self.check_rotation(MAX64 - total, [(total, False)], solo)
            with self.assertRaises(ValueError):
                next(rotate(MAX64 - total + 1, [(total, False)]))
            for lead, final_group in zip(leads, example.groups()[2:]):
                # Recording may end on an individual confirmed control within
                # a group. Only live channel changes require complete groups.
                spans = list(epochs(total, lead, (0, 0)))
                self.assertEqual(len(spans) - 1, cuts)
                self.assertEqual(sum(n for n, _ in spans), total)
                if cuts:
                    last_group = (spans[0][0] - lead) // 4 - 1
                    self.assertEqual(last_group, int(final_group, 16))
                    self.assertEqual(spans[1:-1], [(WORD, True)] * (cuts - 1))
                self.check_rotation(WORD + 1, spans, coop)

    def test_solo_input_skips_transport_sequences_without_wrapping_the_cursor(self):
        self.assertIn("coop_slots = 0", ARCH)
        self.assertIn("present = 1", ARCH)
        self.assertIn("fixed sequence = 0", ARCH)
        self.assertIn("constant zero row sequence", D40)

        def advance(raw, expected):
            row = Reader(raw).control()
            if row.index != expected or expected == MAX64 or row.sources != ((0, 0),):
                raise ValueError("invalid local row")
            return expected + 1

        for first in (0, LIMIT-1, WORD-1, 17*WORD-1, MAX64-2):
            cursor = first
            for control in (first, first+1):
                raw = batch(Control(control, ((0, 0),)))
                cursor = advance(raw, cursor)
                self.assertRaises(ValueError, advance, raw, cursor)
            self.assertEqual(cursor, first + 2)
        for sources in (((1, 0),), ((0, 1),), ((0, 0), (1, 0))):
            self.assertRaises(ValueError, advance, batch(Control(WORD, sources)), WORD)
        self.assertRaises(ValueError, advance, batch(Control(MAX64, ((0, 0),))), MAX64)

    def test_empty_confirmed_prefix_and_last_encodable_window(self):
        self.assertIn("4 × (tick − C) + slot", D40)
        for first in (0, 7, WORD - 1, MAX64 - 8):
            end = first+8
            mask = 0
            for tick in range(first, end):
                for slot in range(4):
                    bit = 4 * (tick-first) + slot
                    self.assertLess(bit, 32)
                    self.assertFalse(mask >> bit & 1)
                    mask |= 1 << bit
            self.assertEqual(mask, 0xffffffff)
            # Before any confirmation there is no index -1 and control 0
            # can be corrected back to the genesis state.
            self.assertEqual(min(range(first, end)), first)
            self.assertEqual(first + ((mask & -mask).bit_length()-1) // 4, first)

    def test_tightest_slot_decides_cut_near_rotation(self):
        # Make the first complete-group ceiling land on either side of the
        # segment limit. Spare residues cannot authorize another group.
        for lead in (15, 16, 17):
            cut = LIMIT + lead - 16
            for spare in range(4):
                bases = (0, WORD - cut - spare, 1)
                for extra in (-1, 0, 1):
                    spans = list(epochs(cut + extra, lead, bases))
                    self.assertEqual(spans, [(min(cut, cut + extra), False)]
                                     + ([(1, True)] if extra > 0 else []))
                    expected = 1 + int(cut + min(extra, 0) > LIMIT) + int(extra > 0)
                    self.check_rotation(WORD - 1, spans, expected)
        with self.assertRaises(ValueError):
            list(epochs(4, 0, (0, WORD - 3)))

    def test_durable_admission_survives_transport_rekeys(self):
        seconds = 40 * 365 * DAY
        budget = WORD - 1  # zero is reserved for durable IDs, unlike sequences
        admission = next(line for line in ARCH.splitlines() if f"{budget:,}" in line)
        rate = Fraction(re.search(r"(\d+\.\d+)/s\b", admission)[1])
        self.assertEqual(rate, round(Fraction(budget, seconds), 3))
        excess = rate * seconds - budget
        self.assertGreater(excess, 0)
        self.assertIn(f"{int(excess):,}", admission)
        spent, phase = 0, 0
        for length, _ in epochs(seconds * HZ, 17, (0, 0)):
            # One ID per 20 controls. Preserve phase across every transport cut.
            issues, phase = divmod(phase + length, 20)
            spent += issues
        self.assertEqual((spent, phase), (3 * seconds, 0))
        carried = budget - 3 * seconds
        self.assertEqual((carried + spent).to_bytes(4, "little"), b"\xff" * 4)
        with self.assertRaises(OverflowError):
            (carried + spent + 1).to_bytes(4, "little")

    def test_distinct_issuance_stress_calendar(self):
        steps = 40 * 366 * DAY * HZ
        facts, handles = subsystem(23), subsystem(35)
        self.assertIn(f"40×366×{DAY}×{HZ}={steps}", handles.replace(" ", ""))
        self.assertIn(f"40×366×{DAY}×{HZ}×64={steps * 64}", facts.replace(" ", ""))
        lane = (1 << (44 - 8)) - 1
        self.assertIn(str(lane), handles)
        self.assertLess(lane, steps)
        self.assertLessEqual(steps, 2 * lane)
        # A restored FIFO with headroom for the 365-day table alone is short.
        previous = lane - (40 * 365 * DAY * HZ + 1) // 2
        self.assertGreater(previous + (steps + 1) // 2, lane)

    def test_paid_calendar_at_low_word_carries(self):
        governor = subsystem(25)
        hz, scale = map(int, re.search(r"U = 1/\((\d+) × (\d+)\)", governor).groups())
        self.assertEqual((hz, scale), (HZ, 1 << 16))
        total = 40 * 365 * DAY * hz
        units = total * 30 * 365 * scale
        self.assertIn(str(units), governor)
        self.assertIn(f"{units:,}", ARCH)
        denominator = hz * scale**2
        step = 30 * scale * (365 * scale)
        for cut in [*range(WORD, total, WORD), total]:
            # Re-enter one step before the boundary. Keep the local remainder
            # through the cut and check the inverse nomination in global U.
            seconds, residue = divmod((cut - 1) * step, denominator)
            for offset in (-1, 0, 1):
                paid = cut + offset
                # First whole nanosecond that funds this control.
                wall_ns = (paid * 10**9 + hz - 1) // hz
                self.assertEqual(wall_ns * hz // 10**9, paid)
                self.assertEqual((wall_ns - 1) * hz // 10**9, paid - 1)
                numerator = seconds * denominator + residue
                self.assertLess(numerator, 1 << 128)
                self.assertLessEqual(seconds, MAX64)
                self.assertEqual(Fraction(numerator, denominator),
                                 Fraction(paid * 30 * 365, hz))
                self.assertEqual(divmod(numerator, 365 * scale), (paid * 30 * scale, 0))
                advance, residue = divmod(residue + step, denominator)
                seconds += advance


if __name__ == "__main__":
    unittest.main()
