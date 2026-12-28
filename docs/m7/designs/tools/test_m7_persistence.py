"""Executable boundary checks for D21 and D30–D34. Uses only the standard library."""

from dataclasses import dataclass
from fractions import Fraction
from functools import cmp_to_key
from heapq import heapify, heappop, merge
from itertools import permutations
from pathlib import Path
from typing import Optional
import struct
import sys
import re
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


def subsystem(number):
    path, = (Path(__file__).resolve().parents[1] / "subsystems").glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8").replace("`", "").replace("**", "")


def values(document, pattern):
    match = re.search(pattern, document)
    if not match:
        raise AssertionError(f"Missing field {pattern}")
    return tuple(int(n.replace(",", ""), 0) for n in match.groups())


D31 = subsystem(31)
D32 = subsystem(32)
SHIFT, = values(D31, r"L = 2\^(\d+)")
PERIOD = 1 << SHIFT
YEAR, = values(D32, r"([\d,]+) minutes/year")
BOARD, OUT = values(D32, r"ModBlackboardWindow\b[^\n]*?(0x[0-9A-F]+)\.\.(0x[0-9A-F]+)")
OUT_START, SCRATCH = values(D32, r"OutboundCommandRing\b[^\n]*?(0x[0-9A-F]+)\.\.(0x[0-9A-F]+)")
MC, DA, STRIPE = values(D32, r"(\d+)/(\d+) distinct dirty (\d+) B")


def encode_birth(birth, origin):
    epoch, residue = divmod(birth - origin, PERIOD)
    if epoch > 0:
        raise ValueError("birth outside current epoch")
    return residue, min(-epoch, 255)


class BirthEpochTests(unittest.TestCase):
    def test_quarter_coverage_with_short_last_batch(self):
        quarters, years = values(D32, r"Q = (\d+) × min\(H,(\d+)\)")
        maximum, = values(D32, r"up to (\d+) quarters")
        # True-quarterly 4-color double-buffered Epoch C synchronization (1 barrier per quarter, up to 200).
        width = 1
        for history in [*range(52), 10000, 100000]:
            end = quarters * min(history, years)
            batches = (end + width - 1) // width
            self.assertLessEqual(batches, maximum)
            start = quarters * max(history - years, 0)
            observed = [start + q for j in range(batches)
                        for q in range(j * width, min((j + 1) * width, end))]
            self.assertEqual(observed, list(range(max(0, history * 4 - 200), history * 4)))
        self.assertEqual(batches, maximum)

    def test_bake_and_runtime_origin_meet_at_day_one(self):
        base = -(PERIOD // 2)
        examples = values(D32, r"(\d+)/(\d+) examples")
        # Count actual crossed boundaries independently of the closed-form ceiling.
        spans = {0, YEAR, *(YEAR * years for years in (49, 50, 51, 1000, 10000, 100000))}
        for boundary in range(-base, YEAR * 100000, PERIOD):
            spans.update((boundary - 1, boundary, boundary + 1))
        for span in spans:
            first_origin = base - ((span + base + PERIOD - 1) // PERIOD) * PERIOD
            self.assertLessEqual(first_origin, -span)
            self.assertLess(-span, first_origin + PERIOD)
            count = len(range(-base, span, PERIOD))
            self.assertEqual(first_origin + count * PERIOD, base)
            if span in (YEAR * 10000, YEAR * 100000):
                self.assertEqual(count, examples[int(span == YEAR * 100000)])
            self.assertEqual(encode_birth(-span, base),
                             (-span - first_origin, min(count, 255)))

    def test_rebase_before_birth_and_noninvertible_saturation(self):
        base = -(PERIOD // 2)
        for epoch in (1, 254, 255, 256, 392):
            boundary = base + epoch * PERIOD
            old = boundary - PERIOD
            self.assertEqual(encode_birth(boundary - 1, old), (PERIOD - 1, 0))
            self.assertRaises(ValueError, encode_birth, boundary, old)
            self.assertEqual(encode_birth(boundary, boundary), (0, 0))
            for birth in (base, base + 1, -YEAR * 100000):
                residue, hi = encode_birth(birth, old)
                self.assertEqual(encode_birth(birth, boundary), (residue, min(hi + 1, 255)))
        # A saturated lane and equal residue do not establish a unique age.
        self.assertEqual(encode_birth(base - 255 * PERIOD, base),
                         encode_birth(base - 256 * PERIOD, base))

    def test_reciprocal_division_on_full_declared_domain(self):
        # Dynamic Granlund-Montgomery GmDiv64: computes exact u128-widened (mul, shift)
        # for canonical 525,600 min/yr AND custom IM4 calendars across full 100k-yr horizon.
        horizon, = values(D32, r"full ([\d,]+)-minute horizons")
        self.assertEqual(horizon, YEAR * 100000)
        for year_len in (YEAR, 360 * 1440, 400 * 1440, 365 * 1440 + 360):
            shift = 63 + (year_len - 1).bit_length()
            multiplier = ((1 << shift) + year_len - 1) // year_len
            self.assertGreater(multiplier, 0)
            self.assertLess(multiplier, 1 << 64)
            # Check exact quotient extrema across [0, PERIOD) and up to 100,000-yr horizon.
            for start in range(0, PERIOD, year_len):
                for minute in (start, min(PERIOD, start + year_len) - 1):
                    self.assertEqual((minute * multiplier) >> shift, minute // year_len)
            for k in (1, 100, 10000, 99999, 100000):
                base = k * year_len
                for minute in (base - 1, base, base + 1):
                    self.assertEqual((minute * multiplier) >> shift, minute // year_len)


def persistent_spans(start, length, limit, regions):
    """Plan writes to validated, disjoint persistent ranges before touching memory."""
    end = start + length
    if length < 0 or start < BOARD or end > limit:
        raise ValueError("protected or out-of-bounds destination")
    stripes = set()
    for lo, hi in regions:
        first, last = max(start, lo), min(end, hi)
        if first < last:
            stripes.update(range(first // STRIPE, (last - 1) // STRIPE + 1))
    return stripes


class GuestJournalTests(unittest.TestCase):
    def test_unaligned_board_and_partial_tail_restoration(self):
        self.assertEqual(BOARD, 0x1080)
        self.assertEqual(OUT, 0x1180)
        self.assertEqual(OUT_START, OUT)
        self.assertEqual(SCRATCH, 0x1480)
        self.assertEqual((SCRATCH - OUT) // 24, 32)
        self.assertEqual(OUT - BOARD, 256)
        limit = SCRATCH + STRIPE + 3
        regions = [(BOARD, OUT), (SCRATCH + 3, limit)]
        for start, size in ((BOARD - 1, 2), (limit, 1), (2**32 - 1, 2)):
            with self.assertRaises(ValueError):
                persistent_spans(start, size, limit, regions)
        self.assertFalse(persistent_spans(OUT, SCRATCH - OUT, limit, regions))
        self.assertFalse(persistent_spans(SCRATCH + 4, 0, limit, regions))
        touched = persistent_spans(BOARD, limit - BOARD, limit, regions)
        self.assertEqual(touched, {BOARD // STRIPE, SCRATCH // STRIPE, limit // STRIPE})
        memory = bytearray([77]) * limit
        images = {index: bytearray(STRIPE) for index in touched}
        for lo, hi in regions:
            for address in range(lo, hi):
                index, offset = divmod(address, STRIPE)
                images[index][offset] = memory[address]
        board_off = BOARD % STRIPE
        out_off = OUT % STRIPE
        limit_off = limit % STRIPE
        self.assertEqual(images[BOARD // STRIPE][:board_off], bytes(board_off))
        self.assertEqual(images[BOARD // STRIPE][out_off:], bytes(STRIPE - out_off))
        self.assertEqual(images[limit // STRIPE][limit_off:], bytes(STRIPE - limit_off))
        memory[:] = bytes([88]) * limit
        for index, image in images.items():
            for offset, value in enumerate(image):
                address = index * STRIPE + offset
                if any(lo <= address < hi for lo, hi in regions):
                    memory[address] = value
        self.assertEqual(memory[:BOARD], bytes([88]) * BOARD)
        self.assertEqual(memory[BOARD:OUT], bytes([77]) * 256)
        self.assertEqual(memory[OUT:SCRATCH + 3], bytes([88]) * (SCRATCH + 3 - OUT))
        self.assertEqual(memory[SCRATCH + 3:], bytes([77]) * STRIPE)

    def test_aggregate_preflight_counts_guest_identity(self):
        for cap in (MC, DA):
            end = SCRATCH + 2 * STRIPE
            regions = [(BOARD, OUT), (SCRATCH, end)]
            journal = {(guest, BOARD // STRIPE) for guest in range(cap - 1)}

            def reserve(guest, start, length):
                writes = {(guest, stripe) for stripe in persistent_spans(start, length, end, regions)}
                if len(journal | writes) > cap:
                    return False
                journal.update(writes)
                return True

            self.assertTrue(reserve(0, BOARD, 1))
            stripe_boundary = ((SCRATCH // STRIPE) + 1) * STRIPE
            self.assertFalse(reserve(0, stripe_boundary - 1, 2))
            self.assertEqual(len(journal), cap - 1)
            self.assertTrue(reserve(cap - 1, BOARD, 1))
            self.assertFalse(reserve(0, SCRATCH, 1))


class ConfirmedBoundaryTests(unittest.TestCase):
    def test_permission_projection_and_failed_cut(self):
        # Words stand for a persistent balance, pending grant, tether, consumed
        # sequence and binding. Reset can write a stripe untouched by XOR.
        head = bytes([7, 1, 1, 12, 3])
        target = bytes([9, 1, 1, 10, 3])
        delta = bytes(x ^ y for x, y in zip(head, target))

        def invert(state):
            return bytearray(x ^ y for x, y in zip(state, delta))

        ram = invert(head)
        self.assertEqual(ram, target)
        disk = bytes([9, 0, 0, 10, 3])
        self.assertNotEqual(ram, disk)
        edits = []
        for index, value in [(1, 0), (2, 0)]:
            edits.append((index, ram[index]))
            ram[index] = value
        self.assertEqual(ram, disk)
        for index, value in [(4, 6), (3, 12), (4, 8)]:
            edits.append((index, ram[index]))
            ram[index] = value
        # A failed final bind cannot simply apply the same XOR again.
        self.assertNotEqual(invert(ram), head)
        for index, old in reversed(edits):
            ram[index] = old
        self.assertEqual(invert(ram), head)

    def test_equal_funding_boundary_is_not_a_deadline_tie(self):
        # Explicit arithmetic for the governor comparator versus rational time.
        # (gap, rate, phase, realm, name), all due in the same integral U.
        events = [(4, 5, 1, 0, "rent"), (3, 4, 1, 2, "wage"),
                  (8, 10, 0, 1, "revoke"), (5, 6, 0, 0, "close")]

        def compare(left, right):
            q1, a1 = divmod(left[0], left[1])
            q2, a2 = divmod(right[0], right[1])
            return (q1 - q2 or a1 * right[1] - a2 * left[1] or
                    left[2] - right[2] or left[3] - right[3])

        oracle = sorted(events, key=lambda x: (Fraction(x[0], x[1]), x[2:4]))
        self.assertEqual(sorted(events, key=cmp_to_key(compare)), oracle)
        self.assertEqual([e[4] for e in oracle], ["wage", "revoke", "rent", "close"])
        self.assertNotEqual(sorted(events, key=lambda x: x[2:4]), oracle)

    def test_local_seconds_and_interrupt_prefixes(self):
        governor = subsystem(25)
        hz, scale = values(governor, r"U = 1/\((\d+) × ([\d,]+)\)")
        offer, crossed = values(subsystem(33), r"offers ([\d,]+) U\..*?cross ([\d,]+) boundaries")
        denominator = hz * scale**2
        rate = 365 * scale
        carry = denominator // 2
        self.assertEqual(offer, 30 * scale)
        self.assertEqual(divmod(carry + offer * rate, denominator), (crossed, 0))
        for prefix in (0, 1, scale - 1, scale, scale + 1, offer):
            whole, remainder = divmod(carry + prefix * rate, denominator)
            suffix = max(0, scale - prefix)
            extra, final = divmod(remainder + suffix * rate, denominator)
            oracle = Fraction(1, 2) + Fraction(365 * max(scale, prefix), hz * scale)
            self.assertEqual(whole + extra + Fraction(final, denominator), oracle)

    def test_clock_and_issue_horizons(self):
        hz, scale = values(subsystem(25), r"U = 1/\((\d+) × ([\d,]+)\)")
        seconds = 40 * 365 * 24 * 3600
        units = seconds * 30 * 365 * hz * scale
        self.assertEqual((units,), values(D31, r"span ([\d,]+) local U units"))
        self.assertGreater(units, 2**64 - 1)
        self.assertLess(units // (hz * scale), 2**64)
        budget, rate_whole, rate_fraction = values(
            subsystem(33), r"([\d,]+) new IDs permit about (\d+)\.(\d+)")
        self.assertEqual(budget, 2**32 - 1)
        self.assertEqual(round(Fraction(1000 * budget, seconds)), 1000 * rate_whole + rate_fraction)
        # A loaded namespace includes spent IDs, even when the live pool is empty.
        self.assertLessEqual(3 * seconds, budget)
        self.assertGreater(3 * seconds + 600_000_000, budget)

    def test_expiry_precedes_period_after_low_word_wrap(self):
        power, = values(subsystem(33), r"strictly below 2\^(\d+) steps")
        half = 1 << power
        modulus = 2 * half
        self.assertEqual(modulus, 2**32)

        def alarm(base, period, expiry):
            # The scheduler retains a full deadline outside the compact horizon.
            low = min((expiry, 0), (period, 1))
            delta, tag = low
            if delta >= half:
                return "wide", base + delta, tag
            return "compact", (base + delta) % modulus, tag

        for base in (modulus - 2, 17 * modulus - 2):
            for period in (2, 16):
                mode, low, tag = alarm(base, period, 2)
                self.assertEqual((mode, low, tag), ("compact", 0, 0))
                remaining = (low - base) % modulus
                self.assertEqual(remaining, 2)
                # Pause on either side of the intervening step.
                clock = base
                for carry in (0, 1, 0, 1):
                    clock += carry
                    self.assertEqual(clock % modulus == low, clock == base + 2)
            self.assertEqual(alarm(base, half, half + 1), ("wide", base + half, 1))

    def test_single_timer_extension_recovers_the_saved_phase(self):
        # A single hot lane may nominate expiry for two unequal periodic phases.
        period, a, b, end, new_end, edit = values(
            subsystem(33), r"For period (\d+) and initial starts (\d+) and (\d+), "
                           r"extend a common expiry from (\d+) to (\d+) at step (\d+)")
        for base in (0, 2**32 - end, 3 * 2**32 - edit):
            starts = (base + a, base + b)
            due = [(min(start + period, base + end)) % 2**32 for start in starts]
            self.assertEqual(due[0], due[1])
            now = base + edit
            saved = struct.pack("<QQ", *starts)
            for refresh in (False, True):
                events = []
                for start in struct.unpack("<QQ", saved):
                    phase = now if refresh else start
                    # Reconstruct from the exact phase, compare to per-step service.
                    first = phase + ((now - phase) // period + 1) * period
                    observed = list(range(first, base + new_end, period))
                    expected = [step for step in range(now + 1, base + new_end)
                                if (step - phase) % period == 0]
                    self.assertEqual(observed, expected)
                    events.append(first - base)
                self.assertEqual(events, [24, 24] if refresh else [16, 18])


def _pack_u24_column(*highs):
    """Pack canonical 3 B (u24 LE) upper-generation FactToken64 side column."""
    return b"".join(int(h).to_bytes(3, "little") for h in highs)


def restore_fact_column(rows, column, owners, generations, capacity):
    """Decode a fixed snapshot against its authenticated scoped owner inventory.

    Uses the canonical 3 B (u24 LE) side column carrying the upper 19 bits of
    35-bit FactToken64 generation (gen = (high << 16) | gen_lo_16 < 2^35).
    """
    keys = [key for key, _ in rows]
    if keys != sorted(owners) or len(column) != 3 * len(rows):
        raise ValueError("ambiguous base rows or incomplete side column")
    restored = {}
    for idx, (key, low) in enumerate(rows):
        high = int.from_bytes(column[3 * idx:3 * idx + 3], "little")
        if not low and not high:
            fact = None
        else:
            if low >> 29 != 1 or high >= 1 << 19:
                raise ValueError("noncanonical link")
            fact = (high << 29) | (low & ((1 << 29) - 1))
            generation, slot = divmod(fact, 1 << 13)
            if slot >= capacity or not generation or generations.get(slot) != generation:
                raise ValueError("invalid or stale fact")
        if fact != owners[key]:
            raise ValueError("owner mismatch")
        restored[key] = fact
    return restored


class FactSnapshotTests(unittest.TestCase):
    def test_generation_carry_and_canonical_absence(self):
        presence, = values(subsystem(23), r"link is (0x[0-9A-Fa-f]+)")
        for generation in (1, 65535, 65536, 65537, 524288, 524289, 2**31 - 1, 2**31, 2**35 - 1):
            for slot in (0, 4095, 8191):
                identity = generation * 8192 + slot
                low = presence + (generation % 65536) * 8192 + slot
                column = _pack_u24_column(0, generation // 65536)
                owners = {1: None, 2: identity}
                args = ([(1, 0), (2, low)], column, owners, {slot: generation})
                self.assertEqual(restore_fact_column(*args, 8192), owners)
                if slot >= 4096:
                    self.assertRaises(ValueError, restore_fact_column, *args, 4096)
        for link, high in ((0, 1), (1, 0), (presence, 0), (presence, 1 << 19),
                           (presence | 1 << 30, 1), (presence | 1 << 31, 1)):
            self.assertRaises(ValueError, restore_fact_column, [(1, link)],
                              _pack_u24_column(high), {1: 65536 << 13}, {0: 65536}, 4096)

    def test_predecessor_cannot_inherit_a_new_binding(self):
        # Generation 1 and 65,537 have the same resident word, even though
        # both the actual generation and the authenticated identity differ.
        low = (1 << 29) | (1 << 13)
        rows = [(1, low), (2, 0)]
        owners = {1: 65537 << 13, 2: None}
        current = {0: 65537}
        correct = _pack_u24_column(1, 0)
        self.assertEqual(restore_fact_column(rows, correct, owners, current, 4096), owners)
        for column in (bytes(6), correct[:3], correct + bytes(3), correct[::-1]):
            self.assertRaises(ValueError, restore_fact_column, rows, column, owners, current, 4096)
        for changed in (rows[:1] * 2, rows[::-1], [(1, low), (3, 0)]):
            self.assertRaises(ValueError, restore_fact_column, changed, correct, owners, current, 4096)
        self.assertRaises(ValueError, restore_fact_column, rows, correct, owners, {0: 1}, 4096)
        self.assertRaises(ValueError, restore_fact_column, rows, correct,
                          {1: 1 << 13, 2: None}, current, 4096)
        # At 524,289 even the low 32 bits alias generation 1.
        newer = {1: 524289 << 13, 2: None}
        self.assertEqual(newer[1] & 0xffffffff, 1 << 13)
        self.assertRaises(ValueError, restore_fact_column, rows, bytes(6), newer, {0: 524289}, 4096)

    def test_section_sizes_include_empty_fields(self):
        society = subsystem(33)
        side = 3  # u24 (3 B LE) side value carrying upper 19 bits of 35-bit FactToken64 gen
        cores = values(society, r"Contracts \| ([\d,]+)/([\d,]+) ×")
        tags = values(society, r"Scene tags \| ([\d,]+)/([\d,]+) ×")
        self.assertEqual(tuple(side * (c + t) for c, t in zip(cores, tags)),
                         values(society, r"Section 9 charges ([\d,]+) / ([\d,]+) B"))
        witnesses = values(society, r"At (\d+)/(\d+) records their")
        self.assertEqual(tuple(side * sum(counts) for counts in zip(cores, tags, witnesses)),
                         values(society, r"three columns to ([\d,]+) / ([\d,]+) B"))
        self.assertEqual((struct.calcsize("<6IHBB") + side, struct.calcsize("<4IHBBI") + side),
                         values(society, r"serialized core and tag to (\d+) B and (\d+) B"))
        self.assertEqual((struct.calcsize("<8I"), side, struct.calcsize("<8I") + side),
                         values(subsystem(34), r"(\d+) \+ (\d+) = (\d+) B per serialized spy"))


class ResidentLayoutTests(unittest.TestCase):
    def test_session_admission_limits(self):
        society = subsystem(33)
        mc, da, stride, small, large, extension = values(
            society, r"Sessions \| (\d+)/(\d+) × (\d+) B cores and (\d+)/(\d+) × (\d+) B compact participant-only overlays")
        budgets = values(subsystem(25), r"UnifiedSessionPool [^|]*\| ([\d,]+) .*?\| ([\d,]+) ")
        self.assertEqual(stride, struct.calcsize("<Q8IHBB"))
        self.assertEqual(extension, 8 * struct.calcsize("<II"))
        remaining = []
        for slots, extras, budget in zip((mc, da), (small, large), budgets):
            masks = 8 * ((slots + 63) // 64 + (extras + 63) // 64)
            remaining.append(budget - slots * stride - extras * extension - masks)
            # An allocated core may be simple. Each live overlay must have one owner.
            def valid(indices):
                attached = sorted(index for index in indices if index)
                return len(indices) <= slots and attached == list(range(1, extras + 1))

            full = list(range(1, extras + 1))
            self.assertTrue(valid(full + [0]))
            self.assertFalse(valid(full + [extras + 1]))
            self.assertFalse(valid(full + [1]))
            self.assertFalse(valid(full[:-1]))
            self.assertFalse(valid(full[:-1] + [extras + 1]))
        self.assertEqual(tuple(remaining), values(society, r"This leaves ([\d,]+) / ([\d,]+) B MC/DA for all other shared"))

    def test_independent_shadow_and_rewind_limits(self):
        governor, progression = subsystem(25), subsystem(30)
        save = values(governor, r"\| CoW [^|]*\| ([\d,]+) .*?\| ([\d,]+) ")
        rewind = values(governor, r"\| Pr2RamDeltaRing [^|]*\| ([\d,]+) .*?\| ([\d,]+) ")
        self.assertEqual(tuple(s // STRIPE - 1 for s in save),
                         values(progression, r"(\d+)/(\d+) CoW data shadows"))
        self.assertEqual(tuple(s // STRIPE for s in rewind),
                         values(progression, r"(\d+)/(\d+)-stripe uncompressed"))

    def test_contract_metadata_and_scene_timer_columns(self):
        society = subsystem(33)
        governor = subsystem(25)
        cores = values(society, r"Contracts \| ([\d,]+)/([\d,]+) ×")
        extensions = values(society, r"maximum ([\d,]+)/([\d,]+) ×")
        size = values(governor, r"UnifiedContractPool [^|]*\| ([\d,]+) .*?\| ([\d,]+) ")
        remaining = []
        for count, extra, budget in zip(cores, extensions, size):
            rows = count * struct.calcsize("<6IHBB") + extra * struct.calcsize("<HBB12s")
            bits = (count + 7) // 8 + (extra + 7) // 8
            roots = 4 * (1 + (count + 15) // 16)
            remaining.append(budget - rows - bits - roots)
        self.assertEqual(tuple(remaining), values(society,
                         r"Left with the block index \| ([\d,]+) B \| ([\d,]+) B"))
        groups = [(n + 63) // 64 for n in cores]
        additions = [(4 * g, 4 * ((2 * g + 31) // 32)) for g in groups]
        self.assertEqual(tuple(x for pair in additions for x in pair), values(society,
                         r"Optional group minima and packed states \| (\d+) \+ (\d+) B \| (\d+) \+ (\d+) B"))
        self.assertEqual(tuple(b - sum(a) for b, a in zip(remaining, additions)), values(society,
                         r"Left for all other controls with the directory \| ([\d,]+) B \| ([\d,]+) B"))
        tags = values(society, r"Scene tags \| ([\d,]+)/([\d,]+) ×")
        size = values(society, r"timer sweep reads ([\d,]+)/([\d,]+) B")
        self.assertEqual(size, tuple(n * struct.calcsize("<I") for n in tags))

    def test_profile_wide_army_banks(self):
        politics = subsystem(34)
        width, = values(politics, r"active_army_mask: u(\d+)")
        banks = values(politics, r"(\d+)/(\d+) banks MC/DA")
        capacity = values(politics, r"(\d+)/(\d+) armies")
        for words, actors in zip(banks, capacity):
            keys = {divmod(actor, width) for actor in range(actors)}
            self.assertEqual(keys, {(bank, slot) for bank in range(words) for slot in range(width)})
            self.assertNotIn(divmod(actors, width), keys)

    def test_army_promotion_needs_both_resources(self):
        combat, physics = subsystem(36), subsystem(8)
        mc, = values(combat, r"(\d+) combat slots")
        da, = values(combat, r"(\d+) allocated combat records")
        ml, = values(physics, r"≤(\d+) active ML Tier-1 actors")
        high, = values(physics, r"All (\d+) \(\d+ ML\) CharacterVirtual")
        full, deck = values(physics, r"DesktopAAA .*?a (\d+)-slot leased Tier-1 pool.*?"
                                     r"\((\d+) Tier-1 slots")
        caps = values(subsystem(34), r"(\d+) on ML, (\d+) on higher MC, "
                                     r"(\d+) on DA or (\d+) on DA with a 2L Deck")
        self.assertEqual(caps, tuple(min(leases, rows) for leases, rows in
                                     ((ml, mc), (high, mc), (full, da), (deck, da))))
        self.assertLess(caps[1], high)
        self.assertLess(caps[2], da)


@dataclass(frozen=True)
class ActorBinding:
    actor_id: int
    citizen_id: Optional[int] = None
    resident_slot: Optional[int] = None


def full_key(row):
    priority, ticket, actor, producer, sequence, slot = row
    return (priority, ticket if ticket is not None else 1 << 64,
            actor.actor_id if actor is not None else 1 << 32, producer, sequence, slot)


def pack_phase(rows):
    """Return all unsigned header keys by slot, or None for a full-tuple phase."""
    def ranks(items):
        distinct = set(items)
        return {value: rank for rank, value in enumerate(sorted(distinct, key=lambda x: (x is None, x)))}

    for _, ticket, actor, *_ in rows:
        if ticket is not None and not 0 <= ticket < 1 << 64:
            raise ValueError("FIFO ticket")
        if actor is not None and not 0 < actor.actor_id < 1 << 32:
            raise ValueError("ActorId")
    fifo = ranks(row[1] for row in rows)
    actors = ranks(row[2].actor_id if row[2] is not None else None for row in rows)
    keys = {}
    for priority, ticket, actor, producer, sequence, slot in rows:
        actor_rank = actors[actor.actor_id if actor is not None else None]
        fields = priority, fifo[ticket], actor_rank, producer, sequence, slot
        key = 0
        # Canonical 64-bit ArbFastHeader64 layout: prio:3 fifo_rank:30 actor_rank:9 prod:4 seq:8 slot:10
        for value, width in zip(fields, (3, 30, 9, 4, 8, 10)):
            if not 0 <= value < 1 << width:
                return None
            key = (key << width) | value
        keys[slot] = key
    return keys


def _lsd_radix_sort_pairs(items):
    """Deterministic multi-pass 8-bit LSD radix sort over canonical 64-bit ArbFastHeader64 keys."""
    arr = list(items)
    if len(arr) <= 1:
        return arr
    # Priority (top 3 bits) is already partitioned by bucket; sort lower 61 bits (8 passes of 8b,
    # skipping any byte where all keys share the same byte value -> 2-4 passes typical).
    for shift in range(0, 64, 8):
        b0 = (arr[0][0] >> shift) & 0xFF
        if all(((k >> shift) & 0xFF) == b0 for k, _ in arr):
            continue
        buckets = [[] for _ in range(256)]
        for pair in arr:
            buckets[(pair[0] >> shift) & 0xFF].append(pair)
        arr = [pair for b in buckets for pair in b]
    return arr


class ArbitrationTests(unittest.TestCase):
    @staticmethod
    def collect(results, groups, width, expected_slots):
        # Each worker retains a private result keyed by canonical job slot.
        by_slot = {}
        for row in results:
            slot = row[-1]
            if not 0 <= slot < groups * width or by_slot.setdefault(slot, row) != row:
                raise ValueError("conflicting or out-of-range completion")
        if set(by_slot) != expected_slots:
            raise ValueError("missing completion")

        keys = pack_phase(by_slot.values())
        if keys is None:
            return sorted(by_slot.values(), key=full_key), None
        priority = [0] * 8
        for slot, row in by_slot.items():
            priority[row[0]] |= 1 << (slot // width)
        order = []
        for p, mask in enumerate(priority):
            candidates = []
            while mask:
                group = (mask & -mask).bit_length() - 1
                mask &= mask - 1
                for slot in range(group * width, (group + 1) * width):
                    if slot in by_slot and by_slot[slot][0] == p:
                        candidates.append((keys[slot], slot))
            for _, slot in _lsd_radix_sort_pairs(candidates):
                order.append(by_slot[slot])
        return order, keys

    def test_header_layout(self):
        layout = "prio:3 fifo_rank:30 actor_rank:9 prod:4 seq:8 slot:10"
        self.assertEqual(sum(int(field.split(":")[1]) for field in layout.split()), 64)
        root = Path(__file__).resolve().parents[1]
        architecture = (root / "m7-architecture.md").read_text(encoding="utf-8")
        capacity = (root / "m7-capacity.md").read_text(encoding="utf-8")
        for doc in (architecture, capacity):
            self.assertIn("(priority, FIFO ticket, ActorId, producer, sequence, slot)", doc)
        for doc in (architecture, subsystem(18), subsystem(21)):
            self.assertIn(layout, doc.replace(" / ", " ").replace(", ", " "))

    def test_actor_order_with_independent_overflow(self):
        # Citizens spawned in reverse durable and resident order. Noncitizens
        # interleave with citizens. Absence follows even the last valid ActorId.
        early = ActorBinding(41, 980, 57)
        late = ActorBinding(73, 3, 2)
        other = ActorBinding(0xffffffff)
        ticket = 1 << 30
        rows = [(1, ticket, None, 0, 0, 0), (1, ticket, other, 0, 0, 1),
                (1, ticket, late, 0, 0, 2), (1, ticket, early, 1, 0, 3),
                (1, ticket, early, 0, 1, 4), (1, ticket, early, 0, 0, 1023),
                (1, ticket - 1, None, 0, 0, 8), (1, None, early, 0, 0, 9),
                (1, (1 << 64) - 1, other, 0, 0, 10), (1, ticket, ActorBinding(55), 0, 0, 12)]
        expected = [8, 1023, 4, 3, 12, 2, 1, 0, 10, 9]
        for extra in ([], [(8, ticket, early, 0, 0, 11)],
                      [(2, ticket, early, 16, 0, 11)], [(2, ticket, early, 0, 256, 11)]):
            phase = rows + extra
            trace, keys = self.collect(phase, 128, 8, {r[-1] for r in phase})
            self.assertEqual(keys is None, bool(extra))
            self.assertEqual(trace, sorted(phase, key=full_key))
            self.assertEqual([r[-1] for r in trace], expected + ([11] if extra else []))
            if keys is not None:
                self.assertTrue(all(0 <= key < 1 << 64 for key in keys.values()))
                self.assertEqual([keys[i] >> 22 & 511 for i in expected], [4, 0, 0, 0, 1, 2, 3, 4, 3, 0])
                self.assertEqual([keys[i] >> 31 & ((1 << 30) - 1) for i in expected],
                                 [0, 1, 1, 1, 1, 1, 1, 1, 2, 3])

    def test_actor_rank_capacity_and_invalid_ids(self):
        # Canonical actor_rank:9 holds up to 512 distinct ranks (256+ DA actors + absent).
        rows = [(1, None, ActorBinding(1000 - i), 0, 0, i) for i in range(513)]
        absent = (1, None, None, 0, 0, 600)
        for n, extra, fits in ((256, [absent], True), (512, [], True),
                               (511, [absent], True), (512, [absent], False), (513, [], False)):
            phase = rows[:n] + extra
            trace, keys = self.collect(phase, 128, 8, {r[-1] for r in phase})
            self.assertEqual(keys is not None, fits)
            self.assertEqual(trace, rows[:n][::-1] + extra)
        for bad in (0, -1, 1 << 32):
            self.assertRaises(ValueError, pack_phase, [(8, None, ActorBinding(bad), 0, 0, 1)])

    def test_priority_groups_merge_independent_of_completion_order(self):
        doc = subsystem(21)
        counts = values(doc, r"For ([\d,]+)/([\d,]+) candidate slots")
        widths = values(doc, r"Each row is u(\d+) MC .*? or u(\d+) DA")
        reserved = values(doc, r"alignment for ([\d,]+)/([\d,]+) B")

        for slots, groups, required in zip(counts, widths, reserved):
            stride = slots // groups
            raw = slots * (struct.calcsize("<QHHBBH") + 2) + groups + slots // 8
            self.assertEqual((raw + 127) // 128 * 128, required)
            # Interleaved FIFO keys [1,4] and [2,3], plus another priority in group 0.
            a, b, c, d = map(ActorBinding, range(1, 5))
            rows = [(1, 1, a, 0, 0, 0), (1, 4, b, 0, 0, 1),
                    (1, 2, c, 0, 0, slots - stride), (1, 3, d, 0, 0, slots - 1),
                    (2, 1, a, 0, 0, 2)]
            expected_slots = {row[-1] for row in rows}
            # Include a redundant hedge. All proposals contend for one resource.
            for completed in permutations(rows + [rows[0]]):
                trace, keys = self.collect(completed, groups, stride, expected_slots)
                self.assertIsNotNone(keys)
                self.assertEqual(trace, sorted(rows, key=full_key))
                self.assertEqual(trace[1][-1], slots - stride)  # first is ineligible
            for replacement in ((1, 1, a, 0, 0, slots - 1),
                                (8, 1, a, 0, 0, slots - 1),
                                (1, 1, a, 0, 16, slots - 1)):
                changed = rows[:3] + [replacement] + rows[4:]
                trace, _ = self.collect(changed, groups, stride, expected_slots)
                self.assertEqual(trace, sorted(changed, key=full_key))
                self.assertRaises(ValueError, self.collect, rows + [replacement], groups, stride, expected_slots)
            self.assertRaises(ValueError, self.collect, rows[:-1], groups, stride, expected_slots)


class CrowdReactionTests(unittest.TestCase):
    def test_reaction_payload_and_batch_limits(self):
        n, = values(D31, r"at most ([\d,]+) source rows")
        stride = (4 * n + 127) // 128 * 128
        self.assertEqual((stride,), values(D31, r"two ([\d,]+) B X/Z columns"))
        mask = 8 * ((n + 63) // 64)
        pinned = 2 * stride + (mask + 127) // 128 * 128
        self.assertEqual((pinned,), values(D31, r"another ([\d,]+) B per immutable batch"))
        self.assertEqual((pinned * 4, pinned * 8),
                         values(D31, r"retained versions require ([\d,]+)/([\d,]+) B"))
        self.assertEqual(((n + 3) // 4,), values(D31, r"up to (\d+) four-lane groups"))
        bus = values(subsystem(25), r"ring holds (\d+) / (\d+) events")
        self.assertEqual(tuple(cap - 1 for cap in bus), values(D31, r"(\d+)/(\d+) MC/DA slots left"))

    def test_reaction_mask_vs_wide_reference(self):
        limit, = values(D31, r"R = 0\.\.([\d,]+)")
        n, = values(D31, r"at most ([\d,]+) source rows")
        # ID, generation, X, Z, realm, storey, visible. Source 3 is active.
        points = [(limit, 0), (1, limit), (0, 0), (2**31 - 1, -(2**31)), (-limit, 0)]
        rows = [(i + 1, i + 3, *points[i % len(points)], i % 11 == 0,
                 i % 13 == 0, i % 17 != 0) for i in range(n)]

        def batch(sources):
            mask, prev = [0] * ((n + 63) // 64), 0
            for lane, (who, gen, x, z, realm, floor, visible) in enumerate(merge(*sources)):
                if lane >= n or who <= prev or gen != who + 2:
                    raise ValueError("unfunded, duplicate or stale")
                prev = who
                if realm or floor or not visible or max(abs(x), abs(z)) > limit:
                    continue
                self.assertLess(x*x + z*z, 2**31)
                if x*x + z*z <= limit**2:
                    mask[lane // 64] |= 1 << (lane % 64)
            return mask

        sources = [rows[offset::4] for offset in range(4)]
        expected = {who for who, _, x, z, realm, floor, visible in rows
                    if not realm and not floor and visible and x*x + z*z <= limit**2}
        bits = batch(sources[::-1])
        self.assertEqual({i + 1 for i in range(64 * len(bits))
                          if bits[i // 64] >> (i % 64) & 1}, expected)
        for count in (150, 300, n):
            # Current L5 order is independent of the ordered input receipt.
            mirrors = {who: gen for who, gen, *_ in reversed(rows[:count])}
            stale = min(expected)
            mirrors[stale] += 1
            delivered = [who for i, (who, gen, *_) in enumerate(rows)
                         if mirrors.get(who) == gen and bits[i // 64] >> (i % 64) & 1]
            self.assertEqual(delivered, sorted((set(mirrors) & expected) - {stale}))
            self.assertEqual(bits, batch(sources))
        self.assertRaises(ValueError, batch, [rows[:10], rows[9:11]])
        self.assertRaises(ValueError, batch, [[(1, 99, *rows[0][2:])]])
        self.assertRaises(ValueError, batch, [rows + [(n + 1, n + 3, *rows[0][2:])]])


if __name__ == "__main__":
    unittest.main()
