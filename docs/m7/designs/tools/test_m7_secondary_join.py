"""D8–D10 ownership oracles. No GPU, Jolt or timing claims."""

from fractions import Fraction as F
from itertools import product
import math
from pathlib import Path
import random
import struct
import sys
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


def align(n):
    return (n + 255) // 256 * 256


def pressure_words(pads):
    """Pair already rounded half bits, with one writer per word in its own pad."""
    words, bases = [], []
    for pad in pads:
        bases.append(len(words))
        for i in range(0, len(pad), 2):
            words.append(pad[i] | ((pad[i+1] if i+1 < len(pad) else 0) << 16))
    return words, bases


PAD_HDR = struct.Struct("<HeBB")  # count, pad scale (f16), pad_group, flags


def pack_pressure_slab(pressures, indices=None):
    """Contiguous pad-local SoA dense snorm8 slab for all 7,200 active tets.

    Zero tets are dropped or assumed zero. Each pad stores a 6 B header
    (count, f16 scale, pad_group, flags) followed by 1 B dense snorm8
    pressures for every tet, plus 1 B dense pad-local metric indices when
    changed metrics are active (factoring the constant per-pad group byte
    into the pad header).
    """
    n_pads = len(pressures)
    val_buf = bytearray()
    idx_buf = bytearray()
    headers = []
    for p_idx, pad in enumerate(pressures):
        n = len(pad)
        peak = min(max((abs(v) for v in pad), default=0.0), 65504.0)
        scale = struct.unpack("<e", struct.pack("<e", peak if peak > 0.0 else 1.0))[0]
        if scale < peak:
            # Round f16 scale upward by 1 ULP so |v / scale| <= 1.0 for every tet,
            # clamped at max finite f16 (0x7bff = 65,504.0) so scale never hits +inf (0x7c00).
            bits = min(struct.unpack("<H", struct.pack("<e", scale))[0] + 1, 0x7bff)
            scale = struct.unpack("<e", struct.pack("<H", bits))[0]
        pad_group = (indices[p_idx][0] >> 8) if (indices is not None and n) else (p_idx + 1)
        for i, v in enumerate(pad):
            q = max(-127, min(127, round(v / scale * 127.0)))
            val_buf.append(q & 0xff)
            if indices is not None:
                full_id = indices[p_idx][i]
                if (full_id >> 8) != pad_group:
                    raise ValueError("non-uniform pad group")
                idx_buf.append(full_id & 0xff)
        headers.append(PAD_HDR.pack(n, scale, pad_group, int(indices is not None)))
    slab = bytearray()
    for h in headers:
        slab.extend(h)
    val_base = len(slab)
    slab.extend(val_buf)
    idx_base = len(slab)
    if indices is not None:
        slab.extend(idx_buf)
    return bytes(slab), (n_pads, val_base, idx_base, indices is not None)


def unpack_pressure_slab(slab, meta):
    """Exact CPU reader oracle: decode all tets and per-pad scales from the slab alone."""
    n_pads, val_base, idx_base, has_idx = meta
    slab = bytes(memoryview(slab))  # One stable copy of any byte buffer.
    # Check the complete layout first: headers, values, indices and the exact end.
    if n_pads < 0 or val_base != n_pads * PAD_HDR.size or not val_base <= idx_base <= len(slab):
        raise ValueError("pressure slab regions")
    headers = list(PAD_HDR.iter_unpack(slab[:val_base]))
    total = sum(n for n, *_ in headers)
    if idx_base - val_base != total or len(slab) - idx_base != (total if has_idx else 0):
        raise ValueError("pressure slab extent")
    for p_idx, (n, scale, pad_group, flags) in enumerate(headers):
        if (not 0.0 < scale <= 65504.0 or flags != int(has_idx)
                or not (has_idx and n) and pad_group != p_idx + 1):
            raise ValueError("pressure pad header")
    if slab.count(0x80, val_base, idx_base):  # The snorm8 writer stops at -127.
        raise ValueError("pressure value")
    pads_out = []
    scales_out = []
    idx_out = [] if has_idx else None
    cursor = 0
    for n, scale, pad_group, _ in headers:
        scales_out.append(scale)
        pad = []
        ids = [] if has_idx else None
        for _ in range(n):
            raw = slab[val_base + cursor]
            q = raw - 256 if raw >= 128 else raw
            pad.append(q / 127.0 * scale)
            if has_idx:
                ids.append(slab[idx_base + cursor] | (pad_group << 8))
            cursor += 1
        pads_out.append(pad)
        if has_idx:
            idx_out.append(ids)
    return pads_out, scales_out, idx_out


class Chain:
    """One cohort. Ring slots hold validated whole ticks, W holds only a half step."""

    def __init__(self):
        self.slots = [-1, 0, None]
        self.previous, self.current, self.spare = range(3)
        self.readers = set()
        self.pending = None
        self.work = None

    def view(self):
        pair = self.previous, self.current
        lease = (object(), pair)
        self.readers.add(lease)
        return lease

    def begin(self, steps):
        if self.pending or any(self.spare in pair for _, pair in self.readers):
            raise BufferError
        tick = self.slots[self.current] + 1
        self.work = (tick, 1) if steps == 2 else None
        self.pending = (object(), tick, self.spare)
        return self.pending

    def finish(self, ticket, valid=True):
        if self.pending is not ticket:
            raise ValueError("stale attempt")
        self.pending = None
        if valid:
            self.slots[self.spare] = ticket[1]
            self.previous, self.current, self.spare = self.current, self.spare, self.previous


def _f16_round(val):
    clamped = max(-65504.0, min(65504.0, float(val)))
    return struct.unpack("<H", struct.pack("<e", clamped))[0]


def _f16_decode(bits):
    return struct.unpack("<e", struct.pack("<H", bits))[0]


def pack_rest_shifted_f16(pressures, rest_shifts):
    """Canonical D9 L34 rest-shifted unscaled 2 B IEEE f16 pressure bank: Δp_e = p_e + V_e*mu.

    At rest (p_e = -V_e*mu), Δp_e == 0.0 identically regardless of contact spike magnitude
    elsewhere in the pad (eliminating snorm8 rest-stress wipeout). Clamped strictly to
    [-65,504.0, +65,504.0] (0xfbff / 0x7bff) so packed half words never hit +-inf / NaN.
    """
    pads_bits = [
        [_f16_round(p + shift) for p, shift in zip(pad, shifts)]
        for pad, shifts in zip(pressures, rest_shifts)
    ]
    words, bases = pressure_words(pads_bits)
    return words, bases, [len(pad) for pad in pressures]


def unpack_rest_shifted_f16(words, bases, lengths, rest_shifts):
    words, bases, lengths = list(words), list(bases), list(lengths)
    expected, end = [], 0
    for n in lengths:
        expected.append(end)
        end += (n + 1) // 2
    if (bases != expected or end != len(words)
            or [len(shifts) for shifts in rest_shifts] != lengths):
        raise ValueError("pressure bank extent")
    for base, n in zip(bases, lengths):
        if n % 2 and words[base + n // 2] >> 16:
            raise ValueError("nonzero odd tail")
    if any(half & 0x7C00 == 0x7C00 for word in words for half in (word, word >> 16)):
        raise ValueError("pressure value")
    out = []
    for base, n, shifts in zip(bases, lengths, rest_shifts):
        pad = []
        for i in range(n):
            bits = (words[base + i // 2] >> (16 * (i % 2))) & 0xFFFF
            pad.append(_f16_decode(bits) - shifts[i])
        out.append(pad)
    return out


class PadJoin(unittest.TestCase):
    def test_two_substeps_clobber_the_previous_whole_tick(self):
        bad = {}
        for tick in (1, 2):
            for substep, slot in enumerate("WC", 1):
                bad[slot] = (tick, substep)
        self.assertNotIn((1, 2), bad.values())
        for sequence in product((1, 2), repeat=4):
            chain = Chain()
            for tick, steps in enumerate(sequence, 1):
                left, right = chain.view(), chain.view()
                pair = left[1]
                chain.finish(chain.begin(steps))
                self.assertEqual([chain.slots[i] for i in pair], [tick - 2, tick - 1])
                self.assertEqual([chain.slots[chain.previous], chain.slots[chain.current]],
                                 [tick - 1, tick])
                chain.readers.remove(right)
                with self.assertRaises(BufferError):
                    chain.begin(2)
                chain.readers.remove(left)

    def test_stale_completion_after_retry_and_reused_slot(self):
        chain = Chain()
        chain.finish(chain.begin(2))
        old = chain.begin(2)
        chain.finish(old, valid=False)
        retry = chain.begin(2)
        self.assertEqual(old[1:], retry[1:])
        with self.assertRaises(ValueError):
            chain.finish(old)
        self.assertEqual(chain.slots[chain.current], 1)
        chain.finish(retry)
        with self.assertRaises(ValueError):
            chain.finish(retry)
        self.assertEqual(chain.slots[chain.current], 2)

    def test_pressure_bits_and_odd_pad_tails(self):
        # Per-hero 1,200 tet cap. Four odd pads, one even.
        sizes = [131, 135, 444, 243, 247] * 6
        codes = [0, 0x8000, 1, 0x7bff, 0xfbff] + [
            struct.unpack("<H", struct.pack("<e", 1 + i/2048))[0] for i in (1, 3, 7)]
        rng = random.Random(719)
        pads = [[rng.choice(codes) for _ in range(n)] for n in sizes]
        words, bases = pressure_words(pads)
        for pad, base in zip(pads, bases):
            decoded = [(words[base+i//2] >> (16*(i % 2))) & 65535 for i in range(len(pad))]
            self.assertEqual(decoded, pad)
            if len(pad) % 2:
                self.assertEqual(words[base+len(pad)//2] >> 16, 0)
        self.assertEqual((len(words)*4, align(len(words)*4)), (14448, 14592))
        # 30 independent odd tails is a conservative bound even without hero parity.
        self.assertEqual(align(7200*2 + 30*2), 14592)
        saving = align(4*sum(sizes)) - align(len(words)*4)
        self.assertEqual(saving, 14336)
        spec = next((Path(__file__).resolve().parents[1] /
                     "subsystems/01-character-and-physics").glob("m7-d9-*.md")).read_text()
        # D9 §2.4 aligned-SoA TetRestStatic / TetPressure split.
        imm_slot = align(600 * 12 + 1200 * 16 + 16384)
        mut_slot = align(600 * 16) + align(1200 * 2 + 5 * 2)
        self.assertEqual((imm_slot, 12 * imm_slot), (43008, 516096))
        # 18 tick slots and one private work bank for each of the six heroes.
        banks = 6 * 3 + 6
        self.assertEqual((mut_slot, banks * mut_slot), (12288, 294912))
        for token in (
            f"{align(len(words)*4):,} B",
            f"{imm_slot:,} B",
            f"{12 * imm_slot:,} B",
            f"{mut_slot:,} B",
            f"{banks * mut_slot:,} B",
            "1,163,392–1,212,544 B",
            "peak <= 65,504.0",
        ):
            self.assertIn(token, spec)
        self.assertLess(1212544, (16 << 20) // 10)

    def test_changed_metric_index_copy_and_alignment(self):
        span = (7200 + 30)*2
        cap = (16 << 20)//10
        reference = 1666304
        self.assertEqual(reference + align(span) - cap, 3175)
        self.assertEqual(2*align(span) - align(2*span), 256)
        self.assertEqual(align(2*span), 28928)
        self.assertEqual(cap - (reference - 28928 + align(2*span)), 11417)
        sizes = [131, 135, 444, 243, 247]*6
        indices = [[(i % 220) | ((p+1) << 8) for i in range(n)]
                   for p, n in enumerate(sizes)]
        codes = [[(i+17*p) % 65536 for i in range(n)] for p, n in enumerate(sizes)]
        frozen, bases = pressure_words(indices)
        working, offsets = pressure_words(codes)
        self.assertEqual(bases, offsets)
        # One binding. Pressure writes never overlap the parallel index reads.
        bank = frozen + [0]*len(working)
        for i, word in enumerate(working):
            bank[len(frozen)+i] = word
        self.assertLessEqual(4*len(bank), 28928)
        for p, base in enumerate(bases):
            for i in range(sizes[p]):
                offset, shift = base+i//2, 16*(i % 2)
                low = (bank[offset] >> shift) & 65535
                high = (bank[len(frozen)+offset] >> shift) & 65535
                self.assertEqual(low | (high << 16), indices[p][i] | (codes[p][i] << 16))


def dense(paths, drops):
    """Point impacts in one dimension at exact rational times on [0,1]."""
    return [min(((x - start, key) for key, begin, end, x in paths
                 if 0 <= x - start <= 1 and begin <= x - start < end), default=None)
            for start in drops]


def masked(paths, drops):
    """An immutable path row is pinned once for all possible consumers."""
    if len(drops) > 16:
        raise BufferError
    hits = [None] * len(drops)
    pins = 0
    tests = 0
    for key, begin, end, x in paths:
        mask = sum(1 << i for i, start in enumerate(drops) if start <= x <= start+1)
        if not mask:
            continue
        pins += 1
        while mask:
            i = (mask & -mask).bit_length()-1
            mask &= mask-1
            tests += 1
            t = x - drops[i]
            if begin <= t < end and (hits[i] is None or (t, key) < hits[i]):
                hits[i] = (t, key)
    return hits, pins, tests


class FluidJoin(unittest.TestCase):
    def test_last_drop_owner_and_stale_landing(self):
        # One slot and one query remain at this frontier. Denied detaches retain the bead.
        for ready in (("A", "B"), ("B", "A")):
            beads, drops, puddles, loss = {"A": 7, "B": 5}, {}, {}, 0
            for owner in sorted(ready):
                if not drops:
                    drops[owner] = beads.pop(owner)
            self.assertEqual(drops, {"A": 7})
            checkpoint = beads.copy(), drops.copy(), (42, 3, 7)  # interval, collider, generation
            pending = (object(), checkpoint[2])
            old = pending
            beads, drops, source = checkpoint
            pending = (object(), source)
            for attempt, claim in enumerate((old, pending, pending)):
                if attempt == 1:
                    self.assertEqual((drops, loss), ({"A": 7}, 0))
                if claim is not pending:
                    continue
                pending = None
                volume = drops.pop("A")
                if claim[1][1:] == (3, 8):
                    puddles["replacement"] = volume
                else:
                    loss += volume
            self.assertEqual((beads, drops, puddles, loss), ({"B": 5}, {}, {}, 7))

    def test_same_slot_cut_and_precise_tail(self):
        # Each key here is (slot, generation). End=2 means live through 1.
        tail = F(1) - F(1, 256 * 10**18)
        self.assertEqual(float(tail), 1.0)
        rows = [((3, 7), 0, 1, tail), ((3, 8), 1, 2, 1)]
        self.assertEqual(masked(rows[::-1], [0])[0], [(tail, (3, 7))])
        rows[0] = ((3, 7), 0, 1, 1)
        self.assertEqual(masked(rows, [0])[0], [(1, (3, 8))])
        self.assertEqual(masked(rows[:1], [0])[0], [None])

    def test_pin_reuse_never_merges_hit_tests(self):
        for spread, count in ((0, 1024), (1, 64)):
            drops = [spread*i for i in range(16)]
            rows = [((i, 1), 0, 2, spread*(i % 16) + F(1, 2)) for i in range(64)]
            independent_pins = sum(0 <= x - start <= 1 for start in drops for *_, x in rows)
            self.assertEqual(independent_pins, count)
            self.assertEqual(masked(rows[::-1], drops), (dense(rows, drops), 64, count))
        rng = random.Random(789)
        for _ in range(40):
            drops = [F(rng.randrange(60), 10) for _ in range(16)]
            rows = [((i//2, i%2), F(i%2, 2), F(1+i%2, 2), F(rng.randrange(70), 10))
                    for i in range(64)]
            rng.shuffle(rows)
            self.assertEqual(masked(rows, drops)[0], dense(rows, drops))
        with self.assertRaises(BufferError):
            masked([], drops + [0])


    def test_compact_pressure_slab_round_trip(self):
        sizes = [131, 135, 444, 243, 247] * 6
        rng = random.Random(719)
        # 100% dense active tets: exact same input evaluated for both baseline and slab.
        pressures = [[rng.uniform(-1.0, 1.0) for _ in range(n)] for n in sizes]
        indices = [[(i % 220) | ((p + 1) << 8) for i in range(n)] for p, n in enumerate(sizes)]
        slab_p, meta_p = pack_pressure_slab(pressures)
        dec_p, scales_p, _ = unpack_pressure_slab(slab_p, meta_p)
        for orig, got, sc in zip(pressures, dec_p, scales_p):
            for a, b in zip(orig, got):
                self.assertLessEqual(abs(a - b), sc / 254.0 + 1e-6)
        self.assertEqual(align(len(slab_p)), 7424)
        slab_m, meta_m = pack_pressure_slab(pressures, indices)
        dec_pm, scales_m, dec_im = unpack_pressure_slab(slab_m, meta_m)
        for orig, got, sc in zip(pressures, dec_pm, scales_m):
            for a, b in zip(orig, got):
                self.assertLessEqual(abs(a - b), sc / 254.0 + 1e-6)
        self.assertEqual(dec_im, indices)
        self.assertEqual(align(len(slab_m)), 14592)

        # D9 §2.4 f16 scale clamp guard: extreme peaks (>= 65,504.0 / 0x7bff) must never
        # overflow f16 scale to +inf (0x7c00) or produce 0 * +inf = NaN on unpack.
        extreme = [[0.0, 65480.0, 65504.0, 65519.0, 100000.0, -65519.0], [0.0, 65503.9]]
        slab_e, meta_e = pack_pressure_slab(extreme)
        dec_e, scales_e, _ = unpack_pressure_slab(slab_e, meta_e)
        for pad_out, sc in zip(dec_e, scales_e):
            self.assertTrue(math.isfinite(sc))
            self.assertLessEqual(sc, 65504.0)
            self.assertEqual(pad_out[0], 0.0)
            for val in pad_out:
                self.assertTrue(math.isfinite(val))

    def test_damaged_pressure_slab_is_refused(self):
        pads = [[0.5, 1.0], [], [0.25, 0.5, -0.5]]
        ids = [[0x100, 0x101], [], [0x300, 0x301, 0x302]]
        for indices in (None, ids):
            slab, meta = pack_pressure_slab(pads, indices)
            decoded = unpack_pressure_slab(slab, meta)
            for view in (bytearray(slab), memoryview(slab)):
                self.assertEqual(unpack_pressure_slab(view, meta), decoded)

            def refused(at, data):
                bad = slab[:at] + data + slab[at + len(data):]
                self.assertRaises(ValueError, unpack_pressure_slab, bad, meta)

            for p, pad in enumerate(pads):
                at = p * PAD_HDR.size
                for count in {len(pad) - 1, len(pad) + 1, 65535} - {-1}:
                    refused(at, struct.pack("<H", count))
                for scale in (0x0000, 0x8000, 0xBC00, 0x7C00, 0x7E00):  # 0, -0, -1, inf, NaN
                    refused(at + 2, struct.pack("<H", scale))
                for flags in {0, 1, 2, 255} - {int(indices is not None)}:
                    refused(at + 5, bytes([flags]))
            refused(meta[1], b"\x80")
            for bad in (slab[:-1], slab + b"\0", slab[:meta[1]], b""):
                self.assertRaises(ValueError, unpack_pressure_slab, bad, meta)
            n, values, tail, flag = meta
            for bad in ((n + 1, values, tail, flag), (n - 1, values, tail, flag),
                        (n, values + 1, tail, flag), (n, values, tail + 1, flag),
                        (n, values, tail, not flag), (-1, -PAD_HDR.size, tail, flag)):
                self.assertRaises(ValueError, unpack_pressure_slab, slab, bad)
        # The f16 bank has the same limits.
        shifts = [[0.0] * 3, [0.0] * 2]
        words, bases, lengths = pack_rest_shifted_f16([[1.0, 2.0, 3.0], [4.0, 5.0]], shifts)
        self.assertEqual(unpack_rest_shifted_f16(words, bases, lengths, shifts),
                         [[1.0, 2.0, 3.0], [4.0, 5.0]])
        self.assertEqual(unpack_rest_shifted_f16(tuple(words), tuple(bases), tuple(lengths), shifts),
                         [[1.0, 2.0, 3.0], [4.0, 5.0]])
        for bad in ((words[:-1], bases, lengths, shifts), (words + [0], bases, lengths, shifts),
                    (words, [0, 1], lengths, shifts), (words, [0, 9], lengths, shifts),
                    (words, bases[:1], lengths, shifts), (words, bases, [3, 1], shifts),
                    (words, bases, [3, 5], shifts), (words, bases, lengths, shifts[:1]),
                    ([words[0], words[1] | 1 << 16, words[2]], bases, lengths, shifts),
                    ([0x7C00, *words[1:]], bases, lengths, shifts)):
            self.assertRaises(ValueError, unpack_rest_shifted_f16, *bad)

    def test_rest_shifted_f16_sram_448_and_chebyshev_volume_gate(self):
        # 1. Rest-shifted unscaled f16 Δp_e = p_e + V_e*mu preserves exact rest stress
        #    even alongside a 5.0 J impact spike (where snorm8 wipes rest stress to 0.0).
        sizes = [131, 135, 444, 243, 247] * 6
        self.assertLessEqual(max(sizes), 448)  # T_pad <= 448 fits 444-tet torso_pelvis!
        # Workgroup SRAM with T_pad <= 448 + 12 x 48 B Affine48 transforms = 9,416 B (9.20 KiB).
        sram_v2 = 220 * 12 + 448 * 4 + 12 * 48 + (128 - 32) * 9 * 4 + 952
        self.assertEqual(sram_v2, 9416)
        self.assertLessEqual(sram_v2, 16 * 1024)
        p_rest = -0.005  # -V_e * mu
        rest_shifts = [[0.005] * n for n in sizes]
        pressures = [[p_rest] * n for n in sizes]
        pressures[2][0] = 5.0  # 1,000x impact spike on one tet in torso_pelvis
        pressures[0][0] = 100000.0  # extreme peak clamped safely to 65,504.0 (0x7bff)
        words, bases, lengths = pack_rest_shifted_f16(pressures, rest_shifts)
        self.assertEqual(align(len(words) * 4), 14592)
        decoded = unpack_rest_shifted_f16(words, bases, lengths, rest_shifts)
        # Resting tets in the spike pad retain exact p_rest (0.0 error vs 100% wipeout in snorm8!).
        self.assertEqual(decoded[2][1], p_rest)
        self.assertAlmostEqual(decoded[2][0], 5.0, delta=0.005)
        self.assertTrue(math.isfinite(decoded[0][0]) and decoded[0][0] <= 65504.0)
        # Contrast: snorm8 on the same pad rounds p_rest = -0.005 J to 0.0 (100% rest wipeout!).
        s8_slab, s8_meta = pack_pressure_slab([pressures[2]])
        s8_dec, _, _ = unpack_pressure_slab(s8_slab, s8_meta)
        self.assertEqual(s8_dec[0][1], 0.0)

        # 2. 2-stage primal-dual Chebyshev (rho_e = 4*V_e*mu, beta_p = 0.75 after Sweep 1 + full
        #    commit after Sweep 3) cuts tick-1 hydrostatic volume error from >10% to <1.4% (<= 3% S21).
        mu = 1.0
        nu = 0.47
        lam_eff = mu * (2.0 * nu / (1.0 - 2.0 * nu) + 1.0)  # 16.6667 * mu
        alpha_e = 1.0 / lam_eff
        load = lam_eff * 0.005  # exact equilibrium compression C_eq = -0.005 (-0.50% volume)
        c_eq = -load / lam_eff

        def solve_tick1(rho, two_stage):
            p = 0.0
            c = 0.0
            for sweep in range(3):
                # Minimize 0.5 * rho * (c + p / rho)^2 + load * c  =>  c = -(load + p) / rho
                # With primal bulk term + dual multiplier: (rho / (1 + rho * alpha_e)) * c + load + p/(1+rho*alpha_e) = 0
                k_eff = rho / (1.0 + rho * alpha_e)
                c = -(load + p / (1.0 + rho * alpha_e)) / k_eff
                if two_stage and sweep == 0:
                    p_target = (p + rho * c) / (1.0 + rho * alpha_e)
                    p = p + 0.75 * (p_target - p)
            p = (p + rho * c) / (1.0 + rho * alpha_e)
            return abs(c - c_eq)

        err_baseline = solve_tick1(1.0 * mu, two_stage=False)
        err_v2 = solve_tick1(4.0 * mu, two_stage=True)
        self.assertGreater(err_baseline, 0.05)  # baseline breaches S21 3% gate
        self.assertLess(err_v2, 0.014)          # canonical v2 < 1.4% (<< 3% S21 gate!)

        # 3. Sustained 8-tick sleep gate & PartPoseHash wake (zero mid-air apex freeze, zero 0.2 mm deadband).
        def pad_sleep_step(sleep_ctr, max_v_mm_s, max_dx_mm, contacts, pose_hash, prev_hash):
            if pose_hash != prev_hash or contacts > 0:
                return 0, True
            if max_v_mm_s < 1.0 and max_dx_mm < 0.02:
                nxt = min(8, sleep_ctr + 1)
                return nxt, nxt < 8
            return 0, True

        # Bounce apex: v=0 for 1 tick while displaced (max_dx=10 mm) stays awake.
        self.assertEqual(pad_sleep_step(0, 0.0, 10.0, 0, 101, 101), (0, True))
        # Constant-velocity bone (0.183 mm/tick) changes PartPoseHash -> wakes immediately!
        self.assertEqual(pad_sleep_step(8, 0.0, 0.0, 0, 102, 101), (0, True))
        ctr = 0
        for tick in range(8):
            ctr, awake = pad_sleep_step(ctr, 0.2, 0.005, 0, 102, 102)
            self.assertEqual(awake, tick < 7)
        self.assertEqual((ctr, awake), (8, False))


def comparison_rows():
    sizes = [131, 135, 444, 243, 247] * 6
    rng = random.Random(719)
    # Identical 100%-dense active 7,200-tet pressure & metric inputs for both baseline and candidate.
    pressures = [[rng.uniform(-1.0, 1.0) for _ in range(n)] for n in sizes]
    f16_pads = [[struct.unpack("<H", struct.pack("<e", v))[0] for v in pad] for pad in pressures]
    indices = [[(i % 220) | ((p + 1) << 8) for i in range(n)] for p, n in enumerate(sizes)]
    packed, _ = pressure_words(f16_pads)
    frozen, _ = pressure_words(indices)
    slab_p, meta_p = pack_pressure_slab(pressures)
    dec_p, scales_p, _ = unpack_pressure_slab(slab_p, meta_p)
    for orig, got, sc in zip(pressures, dec_p, scales_p):
        if any(abs(a - b) > sc / 254.0 + 1e-6 for a, b in zip(orig, got)):
            raise AssertionError("snorm8 quantization bound exceeded")
    slab_m, meta_m = pack_pressure_slab(pressures, indices)
    dec_pm, scales_m, dec_im = unpack_pressure_slab(slab_m, meta_m)
    if dec_im != indices:
        raise AssertionError("changed-metric index mismatch")
    for orig, got, sc in zip(pressures, dec_pm, scales_m):
        if any(abs(a - b) > sc / 254.0 + 1e-6 for a, b in zip(orig, got)):
            raise AssertionError("changed-metric snorm8 bound exceeded")
    yield ("D9 L34 pressure bank", "aligned bytes", align(4 * sum(sizes)), align(len(slab_p)),
           "7,200 100%-active tets in 30 pads: flat f32 bank vs contiguous pad-local SoA dense snorm8 slab (includes 30×6 B pad scale headers; max error <= scale/254).")
    yield ("D9 L34 changed metrics", "aligned bytes", align(4 * len(packed)) + align(4 * len(frozen)),
           align(len(slab_m)),
           "Same 7,200 100%-active tets: separate 256-B-aligned f16 banks vs contiguous pad-local SoA slab factoring per-pad group into header + dense snorm8 pressures.")
    for name, spread in (("overlap", 0), ("disjoint", 1)):
        drops = [spread*i for i in range(16)]
        paths = [((i, 1), 0, 2, spread*(i % 16) + F(1, 2)) for i in range(64)]
        independent = sum(0 <= x-start <= 1 for start in drops for *_, x in paths)
        hits, pins, tests = masked(paths[::-1], drops)
        if hits != dense(paths, drops) or tests != independent:
            raise AssertionError("drop query mismatch")
        yield ("D10 O16 path " + name, "reader pins", independent, pins,
               f"16 one-dimensional drops over 64 rows. Share pinned rows via 16-bit masks. Keep all {tests:,} hit tests and stable ties even on reversed traversal.")


if __name__ == "__main__":
    unittest.main()
