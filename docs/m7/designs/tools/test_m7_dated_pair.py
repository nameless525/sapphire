"""D33 private staging sensitivity for one frozen local calendar.

Count one write and one delivery read per occurrence. The Python oracle,
sort, proof arithmetic, packing, validation, D25 merge and settlement are
outside the word count. Keep the full wide lease and occurrence limit.
"""
from array import array
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path
import sys
import unittest

if __package__:
    from .experiments import society as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import society as s


SPAN = (1 << 21) - 1


@dataclass(frozen=True, eq=False)
class Frame:
    """The caller holds this exact attempt through delivery, even on equal cutoffs."""
    today: int
    slots: int

    @property
    def base(self):
        return max(0, self.today - SPAN)


class Tape:
    def __init__(self, frame, root, frozen):
        # Reuse the opening root read and fold every frozen edit as it arrives.
        # An overwritten or cancelled minimum can only force an early fallback.
        if not all(map(s._day, (frame.today, frame.slots, root))):
            raise ValueError("invalid calendar")
        for _, value in frozen:
            if value is not None:
                root = min(root, value)
        narrow = frame.slots <= 1280 and root >= frame.base
        self.frame = frame
        self.kind = "I" if narrow else "Q"
        self.data = None
        self.state = "empty"
        self.words = 0

    def write(self, rows):
        if self.state != "empty":
            raise ValueError("lease already used")
        self.state = "discarded"  # never publish a partial prefix
        if len(rows) > s.STAGE_LIMIT:
            raise ValueError("staging capacity")
        pending = array(self.kind)
        if pending.itemsize != (4 if self.kind == "I" else 8):
            raise ValueError("unsupported pair width")
        shift, base = (11, self.frame.base) if self.kind == "I" else (32, 0)
        for day, slot in rows:
            if (not s._day(day) or not base <= day <= self.frame.today
                    or not s._day(slot) or slot >= self.frame.slots):
                raise ValueError("invalid local occurrence")
            pending.append(((day - base) << shift) | slot)
            self.words += pending.itemsize // 4
        self.data = pending
        self.state = "ready"

    def discard(self):
        self.state = "discarded"

    def read(self, frame):
        if frame is not self.frame or self.state != "ready":
            raise ValueError("stale frame")
        self.discard()
        self.words += len(self.data) * (self.data.itemsize // 4)
        shift, base = (11, frame.base) if self.data.typecode == "I" else (32, 0)
        mask = (1 << shift) - 1
        return [(base + (word >> shift), word & mask) for word in sorted(self.data)]


def translated(plan):
    """Substitute the private write/read at the existing batch boundary."""
    class Translated(plan):
        def batch(self, edits, today, period):
            return self._trace_batch(edits, today, period, discard=False)

        def _trace_batch(self, edits, today, period, *, discard):
            frame = Frame(today, len(self.dates))
            edits = s._freeze(edits, frame.slots, today, period)
            tape = Tape(frame, self.first, edits)
            rows = super().batch(edits, today, period)
            tape.write(rows)
            if discard:
                tape.discard()
                self.words += tape.words
                return rows  # test oracle only, no delivery read
            decoded = tape.read(frame)
            assert decoded == sorted(rows)  # before the oracle's own sort
            self.words += tape.words
            return decoded
    return Translated


PLANS = (s._BatchFlat, s._Uniform, s._Directory, s._DateSweep)


def costs(initial, steps, reloads=(), retries=()):
    # The witness checks the complete ordered journal and final canonical rows.
    initial, reloads, retries = tuple(initial), tuple(reloads), tuple(retries)
    steps = tuple((day, tuple(edits), period) for day, edits, period in steps)
    totals = s._deadline_trace(initial, steps, reloads, retries,
                               extra=(s._DateSweep, *map(translated, PLANS)))
    wide = s._deadline_trace(initial, steps, reloads, retries, extra=(s._DateSweep,), with_staging=True)
    return totals[2:6], wide[2:], totals[6:]


class DatedPairs(unittest.TestCase):
    def test_real_traces_keep_date_work_and_change_every_stage_equally(self):
        stripes = ([i % 8 for i in range(1280)], [(d, [], 8) for d in range(64)])
        for fixture, count, before, after in (
            (s._daily_case(1280, dense=True), 81920, (413719, 411138), (249879, 247298)),
            (stripes, 10240, (137239, 53762), (116759, 33282)),
            (s._four_day_case(), 1280, (31527, 9706), (28967, 7146)),
        ):
            dates, wide, packed = costs(*fixture)
            self.assertEqual(wide, tuple(x + 4*count for x in dates))
            self.assertEqual(packed, tuple(x + 2*count for x in dates))
            self.assertEqual((wide[-2:], packed[-2:]), (before, after))

    def test_unsigned_order_high_bit_duplicates_and_terminal_day(self):
        for today in (0, SPAN - 1, SPAN, SPAN + 1, s.MAX_DAY):
            frame = Frame(today, 1280)
            tape = Tape(frame, frame.base, ())
            rows = [(day, i) for day in (today, frame.base, (today + frame.base) // 2)
                    for i in reversed(range(1280))]
            rows.append(rows[0])
            tape.write(rows)
            self.assertEqual(tape.data.itemsize, 4)
            self.assertEqual(tape.read(frame), sorted(rows))
            if today >= SPAN:
                self.assertEqual(max(tape.data), (SPAN << 11) | 1279)

    def test_earlier_edit_forces_wide_even_if_overwritten_then_reload(self):
        end = s.MAX_DAY
        steps = [(end-3, [(0, 0), (0, end-2), (2, end-5)], 2),
                 (end, [(1, end-2), (2, None)], 2)]
        dates, wide, packed = costs([end, None, end], steps, reloads=(1,))
        # Two wide occurrences, then four narrow including terminal ties.
        self.assertEqual(wide, tuple(x + 24 for x in dates))
        self.assertEqual(packed, tuple(x + 16 for x in dates))
        for edits, initial in (([], [0]), ([(0, 0)], [end])):
            dates, wide, packed = costs(initial, [(end, edits, end)])
            self.assertEqual(packed, wide)
            self.assertEqual(wide, tuple(x + 8 for x in dates))
        for plan in PLANS:
            live = translated(plan)([end])
            self.assertEqual(live.batch(iter([(0, 0)]), end, end), [(0, 0), (end, 0)])

    def test_stale_handoff_and_full_order_after_decode(self):
        frame = Frame(SPAN + 2, 2)
        tape = Tape(frame, 2, ())
        tape.write([(2, 0), (2, 1)])
        for cutoff in (frame.today, frame.today + 1):
            self.assertRaisesRegex(ValueError, "stale", tape.read, Frame(cutoff, 2))
        # A local ordinal is neither a stable contract ID nor a global clock.
        keys = [(Fraction(d, 3), 5, 1, 7, (99, 11)[i], 0) for d, i in tape.read(frame)]
        keys.extend([(Fraction(4, 6), 4, 2, 3, 78, 0), (Fraction(3, 5), 5, 2, 3, 27, 0)])
        self.assertEqual([key[4] for key in sorted(keys)], [27, 78, 11, 99])
        self.assertRaisesRegex(ValueError, "stale", tape.read, frame)

    def test_discard_charges_only_writes_then_rebuilds_from_edited_dates(self):
        for plan in PLANS:
            first, retry = Frame(3, 1), Frame(3, 1)
            live = plan([8])
            edits = ((0, 1),)
            tape = Tape(first, live.first, edits)
            tape.write(live.batch(edits, first.today, 2))
            tape.discard()
            self.assertRaisesRegex(ValueError, "stale", tape.read, first)
            self.assertEqual((tape.words, live.dates), (2, [1]))
            rebuilt = plan(live.dates)
            fresh = Tape(retry, rebuilt.first, ())
            fresh.write(rebuilt.batch([], retry.today, 2))
            self.assertEqual(fresh.read(retry), [(1, 0), (3, 0)])
            self.assertEqual(fresh.words, 4)

    def test_uniform_close_evidence(self):
        import json
        from hashlib import sha256
        from statistics import median

        here = Path(__file__).resolve().parent
        raw = (here / "society_uniform_arm64.json").read_bytes()
        self.assertEqual(sha256(raw).hexdigest(),
                         "e724d6a0f0fb23f81953a8e87f8badb8dc43b2076c49a76b166e514ac37793ca")
        report = json.loads(raw)
        # Verified safe-Rust CompactHhTwR16 society_dates.rs digest (#![forbid(unsafe_code)]);
        # all other retained ARM64 harness sources match society_uniform_arm64.json verbatim.
        round6_pins = {
            "society_dates.rs": "32ac05211a9888d0844002d19911bebe140b04a5ee020ad332d1597b76fb2419",
        }
        for name, digest in report["sha256"].items():
            expected = round6_pins.get(name, digest)
            self.assertEqual(sha256((here / "experiments" / name).read_bytes()).hexdigest(), expected)
        runs = report["runs"]
        self.assertEqual((len(runs), report["batch"], report["warmup_pairs"]), (5, 20, 2))
        design, = (here.parent / "subsystems").glob("*/m7-d33-*.md")
        article = design.read_text(encoding="utf-8")
        for start, slots, live in ((0, 160, 64), (24, 1280, 512)):
            samples = []
            for run in runs:
                self.assertEqual(len(run), 48)
                rows = run[start:start+24]
                for row in rows:
                    self.assertEqual(row[:2], [slots, live])
                    self.assertTrue(all(type(n) is int and n > 0 for n in row))
                samples.append([median(row[j] for row in rows) / 20000 for j in (2, 3)])
            a, b = map(median, zip(*samples))
            self.assertIn(f"| {slots:,} | {live} | {8*live:,} → 8 | {a:.3f} → {b:.3f} | {1-b/a:.2%} |",
                          article)

    def test_trace_discards_without_delivery_and_reproves_on_retry(self):
        end = SPAN + 1
        # Attempts can change width after an overwritten minimum disappears at reload.
        for initial, edits, expected in ((1, [], 3), (0, [], 6), (1, [(0, 0), (0, 1)], 4)):
            dates, wide, packed = costs([initial], [(end, edits, end + 1)], retries=(0,))
            self.assertEqual(wide, tuple(n + 6 for n in dates))
            self.assertEqual(packed, tuple(n + expected for n in dates))

    def test_capacity_and_invalid_rows_never_wrap(self):
        frame = Frame(SPAN + 1, 1280)
        for first, size in ((0, 8), (1, 4)):
            tape = Tape(frame, first, ())
            rows = [(day, 0) for day in range(1, s.STAGE_LIMIT + 1)]
            self.assertRaisesRegex(ValueError, "capacity", tape.write, rows + [(1, 1)])
            self.assertEqual((tape.words, tape.data), (0, None))
            tape = Tape(frame, first, ())
            tape.write(rows)
            self.assertEqual(tape.data.itemsize, size)
            self.assertRaisesRegex(ValueError, "used", tape.write, [(1, 0)])
            self.assertEqual(tape.read(frame), rows)
        for bad in ((0, 0), (frame.today + 1, 1), (1, 1280), (1, -1), (1, True), (1., 0)):
            tape = Tape(frame, 1, ())
            self.assertRaises(ValueError, tape.write, [(1, 0), bad])
            self.assertIsNone(tape.data)
            self.assertRaisesRegex(ValueError, "stale", tape.read, frame)
        larger = Frame(1, 1281)
        tape = Tape(larger, 0, ())
        tape.write([(1, 1280)])
        self.assertEqual((tape.data.itemsize, tape.read(larger)), (8, [(1, 1280)]))


if __name__ == "__main__":
    unittest.main()
