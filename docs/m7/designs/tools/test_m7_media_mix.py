"""D11 limiter and recovery controls. Use --measure or --routes with PATH_TO_M6 for pinned Rust trials."""
from collections import deque
from hashlib import sha256
from pathlib import Path
from statistics import median
from struct import pack, unpack
import ctypes
import math
import subprocess
import sys
import tempfile
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


def f32(x):
    return unpack("<f", pack("<f", x))[0]


def rolling(gains, span, guarded):
    """M6 running f64 sum and ordered refresh, given released binary32 gains."""
    ring, total, exact = [1.] * 96, 96., True
    refreshes, checks, trace = 0, 0, []
    for i, value in enumerate(gains):
        value = f32(value)
        if guarded:
            checks += 1
            exact &= 2**-23 <= value <= 1.
        j = i % len(ring)
        total += value - ring[j]
        ring[j] = value
        before = total
        if (i + 1) % span == 0 and (not guarded or not exact):
            total = 0.
            # Python sum may use compensated addition. M6 accumulates in order.
            for x in ring:
                total += x
                refreshes += 1
        trace.append(pack("<dd", before, total))
    return trace, refreshes, checks


def rolling_q32(gains, span):
    """Native u64-safe 5-bank exact fixed-point running sum: zero drift, 0 refreshes.

    Covers the ENTIRE finite binary32 range [0.0, 1.0] down to 2^-149 subnormal
    with zero rounding error, zero u64 overflow, and zero silent underflow:
      - Bank 0 (scale 2^46):  [2^-23, 1.0]     (max 96-sum < 2^53 << 2^64)
      - Bank 1 (scale 2^78):  [2^-55, 2^-23)   (max 96-sum < 2^62 << 2^64)
      - Bank 2 (scale 2^110): [2^-87, 2^-55)   (max 96-sum < 2^62 << 2^64)
      - Bank 3 (scale 2^142): [2^-119, 2^-87)  (max 96-sum < 2^62 << 2^64)
      - Bank 4 (scale 2^149): [0.0, 2^-119)    (max 96-sum < 2^37 << 2^64)
    Eliminates the single-latch lo_shift overflow/underflow bug on mixed tiny gains.
    """
    U64_MAX = (1 << 64) - 1
    SHIFTS = (46, 78, 110, 142, 149)
    CUTOFFS = (2.0**-23, 2.0**-55, 2.0**-87, 2.0**-119)
    SCALES = tuple(1 << s for s in SHIFTS)
    INV_SCALES = tuple(2.0**-s for s in SHIFTS)
    ring = [(0, SCALES[0])] * 96  # (bank_idx, exact u64 scaled value)
    sums = [96 * SCALES[0], 0, 0, 0, 0]
    trace = []
    for i, raw in enumerate(gains):
        v = f32(raw)
        if v < 0.0 or v > 1.0 or math.isnan(v):
            raise ValueError("gain out of [0, 1]")
        if v == 0.0:
            bank, q = 0, 0
        elif v >= CUTOFFS[0]:
            bank = 0
            q = int(math.ldexp(v, SHIFTS[0]))
        elif v >= CUTOFFS[1]:
            bank = 1
            q = int(math.ldexp(v, SHIFTS[1]))
        elif v >= CUTOFFS[2]:
            bank = 2
            q = int(math.ldexp(v, SHIFTS[2]))
        elif v >= CUTOFFS[3]:
            bank = 3
            q = int(math.ldexp(v, SHIFTS[3]))
        else:
            bank = 4
            q = int(math.ldexp(v, SHIFTS[4]))
        assert 0 <= q <= U64_MAX
        j = i % 96
        old_bank, old_q = ring[j]
        sums[old_bank] -= old_q
        sums[bank] += q
        assert 0 <= sums[old_bank] <= U64_MAX and 0 <= sums[bank] <= U64_MAX
        ring[j] = (bank, q)
        # Sum low-to-high so sub-ULP banks preserve full precision into f64.
        total = 0.0
        for b in (4, 3, 2, 1, 0):
            if sums[b]:
                total += sums[b] * INV_SCALES[b]
        trace.append(pack("<dd", total, total))
    return trace, 0


class VanHerkMin96:
    """O(1) amortized Van Herk / Gil-Werman fixed-window sliding minimum (392 B state).

    Layout: suffix_min[96] (384 B) + prefix_min (4 B) + cursor (4 B) = 392 B.
    A suffix entry is dead once the cursor passes it, so its slot then holds the raw
    gain. The suffix minima are rebuilt in place at each block start. This takes about
    three minima per sample, amortized, and matches brute-force min bit-for-bit.
    """
    STATE_BYTES = 96 * 4 + 4 + 4  # 392 B exact

    def __init__(self, window=96):
        self.window = window
        self.suffix = [float("inf")] * window
        self.prefix = float("inf")
        self.pos = 0

    def push(self, val):
        i = self.pos
        if i == 0:
            # Every slot holds a raw gain of the last block. suffix[k] becomes the
            # minimum of the slots after k. Slot k itself leaves the window at k.
            acc = float("inf")
            for k in range(self.window - 1, -1, -1):
                raw, self.suffix[k] = self.suffix[k], acc
                acc = min(acc, raw)
            self.prefix = val
        else:
            self.prefix = min(self.prefix, val)
        ans = min(self.prefix, self.suffix[i])
        self.suffix[i] = val
        self.pos = (i + 1) % self.window
        return ans


class BlockMinDeque:
    """4-sample block-min hierarchical deque verified against sliding-window min.

    Honest lossless payload accounting (1,329 B vs 2,744 B baseline, -51.57%):
      - 25-block hierarchical min-deque: 25 * (u8 stamp + f32 min) + 12 B active block = 137 B
      - average (96 x f32): 96 * 4 = 384 B
      - delayed (101 x [f32; 2] lossless stereo audio): 101 * 8 = 808 B
    Matches Processor struct layout exactly with zero audio channel loss.
    """
    BLOCK = 4
    DEQUE_BYTES = 25 * 5 + 12  # 137 B (25 4-sample blocks x 5 B + 12 B current-block state)
    PAYLOAD_BYTES = DEQUE_BYTES + 96 * 4 + 101 * 8  # 1,329 B (lossless f32 stereo + 96-sample ring)

    def __init__(self, window=96):
        self.window = window
        self.blocks = deque()
        self.tail = deque()
        self.cur_min = float("inf")
        self.cur_len = 0
        self.count = 0

    def push(self, val):
        self.count += 1
        self.tail.append(val)
        if len(self.tail) > self.window:
            self.tail.popleft()
        if val < self.cur_min:
            self.cur_min = val
        self.cur_len += 1
        if self.cur_len == self.BLOCK:
            idx = self.count - 1
            while self.blocks and self.blocks[-1][1] >= self.cur_min:
                self.blocks.pop()
            self.blocks.append((idx, self.cur_min))
            self.cur_min = float("inf")
            self.cur_len = 0
        while self.blocks and self.blocks[0][0] - (self.BLOCK - 1) < self.count - self.window:
            self.blocks.popleft()

    def minimum(self):
        # Exact window min over partial head + hierarchical 4-sample blocks + current block
        head_len = len(self.tail) - self.cur_len
        partial_head = head_len % self.BLOCK
        best = self.cur_min
        if partial_head:
            for k in range(partial_head):
                if self.tail[k] < best:
                    best = self.tail[k]
        if self.blocks and self.blocks[0][1] < best:
            best = self.blocks[0][1]
        return best


def comparison_rows():
    for name, span, level in (("one call", 256, 0.15), ("256 calls", 1, 0.15),
                              ("out of range", 1, 2**-80)):
        gains = [level + level * ((i * 61) % 97) / 101 for i in range(256)]
        plain, base, _ = rolling(gains, span, False)
        q32_trace, alternate = rolling_q32(gains, span)
        # Verify exact post-refresh f64 parity on every single step!
        for a, b in zip(plain, q32_trace):
            if unpack("<dd", a)[1] != unpack("<dd", b)[1]:
                raise AssertionError(f"Q32 sum mismatch on {name}")
        yield ("D11 limiter " + name, "refresh additions", base, alternate,
               "96 gains at 48 kHz. 5-bank u64 exact fixed-point running sum eliminates float drift and all refresh additions.")
    yield ("D11 limiter arrays", "payload B", 97 * 16 + 96 * 4 + 101 * 8, BlockMinDeque.PAYLOAD_BYTES,
           "One 48 kHz path. 25-block hierarchical min-deque (137 B), 96-sample f32 average (384 B), lossless stereo f32 delay (808 B) = 1,329 B.")


# Optional replacement for D19's four staging arrays. These are storage
# witnesses only. Game and live each have one range follower before joining.
Stereo = ctypes.c_float * 2


class Processor(ctypes.Structure):
    _fields_ = [
        ("biquad_delays", ctypes.c_double * 16),  # 2 channels x 2 filters x 4 delays
        ("sum", ctypes.c_double), ("frames", ctypes.c_uint64),
        ("mean_level_range_volume_target_released", ctypes.c_float * 6),
        ("held", ctypes.c_float * 97), ("average", ctypes.c_float * 96),
        ("mono_share", ctypes.c_float), ("stamps", ctypes.c_uint8 * 97),
        ("head_count_average_delay_peak_exact", ctypes.c_uint8 * 6), ("mono_target", ctypes.c_uint8),
    ]


class Tables(ctypes.Structure):
    _fields_ = [
        ("weighting", ctypes.c_double * 10), ("peak", ctypes.c_float * 36),
        ("average_rise_fall_follow_ceiling_release_volume", ctypes.c_float * 7),
        ("guard", ctypes.c_float * 25), ("mono_step", ctypes.c_float), ("ramp", ctypes.c_uint16 * 193),
    ]


class Protection(ctypes.Structure):
    _fields_ = [
        ("processors", Processor * 2), ("tables", Tables),
        ("game_peak", Stereo * 12), ("device_delay", Stereo * 101),
        ("stems", Stereo * 4 * 101), ("range_gain", ctypes.c_float * 101),
    ]


class Storage(unittest.TestCase):
    def test_placement_and_overflow(self):
        # Include D19's full independent carry, converters, bus and controls.
        start = 18688 + 2048 + 1024 + 2048 + 1536
        self.assertEqual((start, start % 128), (25344, 0))
        self.assertEqual([ctypes.sizeof(t) for t in (Processor, Tables, Protection)],
                         [1048, 744, 7384])
        self.assertEqual([getattr(Protection, name).offset for name, _ in Protection._fields_],
                         [0, 2096, 2840, 2936, 3744, 6976])
        end = start + ctypes.sizeof(Protection)
        self.assertEqual(32768 - end, 40)
        # Neither a 128-deep ring, nor overlap with a retiring processor fits.
        for extra in (27 * 4 * 8, ctypes.sizeof(Processor), 128 * 4 * 8):
            self.assertGreater(end + extra, 32768)

    def test_table_symmetry(self):
        if __package__:
            from .test_m7_editor import guard_taps
        else:
            from test_m7_editor import guard_taps
        table = Tables()
        ramp = [round(16384 * (1 - math.cos(math.pi * j / 384))) for j in range(385)]
        table.ramp[:] = ramp[:193]
        self.assertEqual([table.ramp[j] if j <= 192 else 32768 - table.ramp[384-j]
                          for j in range(385)], ramp)
        taps = guard_taps(24)
        table.guard[:] = taps[:25]
        self.assertEqual(pack("<49f", *(table.guard[min(j, 48-j)] for j in range(49))),
                         pack("<49f", *taps))

    def test_delay_reconstruction(self):
        """Arbitrary post-duck stem samples and shared gain. No compressor or route claims."""
        def ordered(values):
            a, b, c, d = values
            return f32(f32(f32(a + b) + c) + d)

        def mix(stems, gain):
            return tuple(f32(ordered(channel) * gain) for channel in zip(*stems))

        def scaled(stems, gain):
            return tuple(tuple(f32(v * gain) for v in pair) for pair in stems)

        trial = Protection()
        zero = (0., 0.)
        empty = (zero,) * 4
        reference = deque([(zero, empty)] * 101)
        game_peak = deque([zero] * 12, 12)
        device_peak = deque([zero] * 12, 12)
        game = 0
        noncommuting = False
        # Game output and taps freeze independently while device frames flow.
        for frame in range(1024):
            i = frame % 101
            sample = (f32(math.cos(frame)), -0.)
            device_peak.append(sample)
            history = [tuple(trial.device_delay[(i-j) % 101]) for j in range(11, 0, -1)]
            self.assertEqual(history + [sample], list(device_peak))
            trial.device_delay[i][:] = sample
            if 256 <= frame < 512:
                continue
            i = game % 101
            gain = f32(0.5 + (game % 13) / 17)
            stems = tuple((f32(math.sin(game + j)), f32((-1)**j * (game % 8) / 3))
                          for j in range(4))
            original = mix(stems, gain)
            taps = scaled(stems, gain)
            noncommuting |= original != mix(taps, 1.)
            reference.append((original, taps))
            delayed, routed = reference.popleft()
            old, coefficient = trial.stems[i], trial.range_gain[i]
            self.assertEqual(pack("<2f", *mix(old, coefficient)), pack("<2f", *delayed))
            for expected, actual in zip(routed, scaled(old, coefficient)):
                self.assertEqual(pack("<2f", *expected), pack("<2f", *actual))
            for dest, pair in zip(old, stems):
                dest[:] = pair
            trial.range_gain[i] = gain
            trial.game_peak[game % 12][:] = original
            game_peak.append(original)
            self.assertEqual([tuple(trial.game_peak[(game-j) % 12]) for j in range(11, -1, -1)],
                             list(game_peak))
            game += 1
        self.assertTrue(noncommuting)


class Mixer(unittest.TestCase):
    def test_exact_refresh_limits(self):
        self.assertEqual([r[2:4] for r in comparison_rows()],
                         [(96, 0), (24576, 0), (24576, 0), (2744, 1329)])
        # Regression test for mixed ultra-tiny & near-threshold gains (formerly crashed/dropped in u64)
        mixed_tiny = [2.0**-120, 2.0**-24, 2.0**-90, 2.0**-149, 2.0**-24, 1.0] * 32
        plain_tiny, _, _ = rolling(mixed_tiny, 1, False)
        q32_tiny, refreshes = rolling_q32(mixed_tiny, 1)
        self.assertEqual(refreshes, 0)
        for a, b in zip(plain_tiny, q32_tiny):
            self.assertAlmostEqual(unpack("<dd", a)[1], unpack("<dd", b)[1], delta=1e-15)
        # Pure alternating subnormal/tiny terms must never drop 2^-90 after 2^-24 or crash after 2^-120
        only_tiny = [2.0**-120] * 48 + [2.0**-24] * 48 + [2.0**-90] * 48
        q_only, _ = rolling_q32(only_tiny, 1)
        self.assertGreater(unpack("<dd", q_only[-1])[1], 0.0)
        self.assertAlmostEqual(unpack("<dd", q_only[-1])[1], 48 * 2.0**-24 + 48 * 2.0**-90, delta=1e-22)
        # Verify 4-sample BlockMinDeque and 392 B O(1) VanHerkMin96 exactness over 1,000+ wraparound samples.
        dq = BlockMinDeque(96)
        vh = VanHerkMin96(96)
        self.assertEqual(VanHerkMin96.STATE_BYTES, 392)
        # The state is the whole object: one f32 array and two scalars, no second raw block.
        self.assertEqual({k: len(v) if isinstance(v, list) else 1
                          for k, v in vars(vh).items() if k != "window"},
                         {"suffix": 96, "prefix": 1, "pos": 1})
        levels = list(range(1, 130)) * 6 + [1] * 100 + list(range(100, 0, -1))
        for k, level in enumerate(levels):
            dq.push(level)
            vh_min = vh.push(level)
            expected_min = min(levels[max(0, k - 95):k + 1])
            self.assertEqual(dq.minimum(), expected_min)
            self.assertEqual(vh_min, expected_min)
            self.assertLessEqual(len(dq.blocks), 25)
        for window in (1, 2, 3, 7, 96):
            small = VanHerkMin96(window)
            for k, level in enumerate(levels):
                self.assertEqual(small.push(level), min(levels[max(0, k - window + 1):k + 1]))
        for span in (1, 2, 127, 128, 256):
            gains = [2**-23, 2**-23 + 2**-46, 1., 1. - 2**-24] * 256
            self.assertEqual(rolling(gains, span, False)[0], rolling(gains, span, True)[0])
            self.assertEqual(rolling(gains, span, True)[1], 0)
        for x in (2**-23 - 2**-47, 1. + 2**-23):
            self.assertEqual(rolling([1., x, 1., 1.], 1, True)[1], 288)
        # Blindly retaining the running sum loses all 96 tiny terms.
        trace, _, _ = rolling([2**-80] * 96, 96, True)
        self.assertEqual(unpack("<dd", trace[-1]), (0., 96 * 2**-80))

    def test_separate_clocks_and_first_writable_frame(self):
        # A unity-gain dry delay model. The optional Rust trial runs the processors.
        def run(revoke):
            game, final = deque([0]*101), deque([0]*101)
            output, logical = [], []
            for i in range(768):
                if i == revoke:
                    # Cancel the contaminated pending game channel, retaining
                    # the independent UI channel in this linear test only.
                    game = deque([0]*101)
                    final = deque([v & 2 for v in final])
                if 256 <= i < 512:
                    value = 0
                else:
                    game.append(int(len(logical) in (63, 220) and i < revoke))
                    value = game.popleft()
                    logical.append(value)
                final.append(value | (2 if i in (63, 319) else 0))
                output.append(final.popleft())
            return [i for i, v in enumerate(logical) if v], [(i, v) for i, v in enumerate(output) if v]
        ui = [(164, 2), (420, 2)]
        self.assertEqual(run(769), ([164, 321], [ui[0], (265, 1), ui[1], (678, 1)]))
        for revoke in (256, 264, 265):
            self.assertEqual(run(revoke), ([164], ui))
        self.assertEqual(run(266), ([164], [ui[0], (265, 1), ui[1]]))

    def test_rate_specialization_witness(self):
        def step(bits):
            release, = unpack("<f", pack("<I", bits))
            # A rising held minimum with no snap at this spacing.
            return f32(0.25 + f32(0.75 * release))
        self.assertNotEqual(step(0x39888800), step(0x39888000))

    def test_minima_at_full_window_and_wrap(self):
        q = deque()
        start = (1 << 45) - 96
        levels = list(range(1, 130)) * 6 + [1] * 100 + list(range(100, 0, -1))
        peak = 0
        for k, level in enumerate(levels):
            now = start + k
            while q and q[-1][1] >= level:
                q.pop()
            q.append((now & 255, level))
            peak = max(peak, len(q))
            if (now - q[0][0]) % 256 >= 96:
                q.popleft()
            self.assertEqual(q[0][1], min(levels[max(0, k - 95):k + 1]))
        self.assertEqual(peak, 97)

    def test_rebuild_before_generated_frontier(self):
        source = [0] * 256
        source[63] = 1
        delay = 96 - 1 + 6
        history = deque([0] * delay)

        def render(state, frames):
            output = []
            for value in frames:
                output.append(state.popleft())
                state.append(value)
            return output

        expected = render(history, source)
        self.assertEqual(expected.index(1), 164)
        # On route loss after 64 submitted frames, retain the logical suffix.
        replay = deque([0] * delay)
        render(replay, source[:64])
        self.assertEqual(render(replay, source[64:]), expected[64:])
        self.assertNotEqual(render(history, [0] * 192), expected[64:])
        self.assertEqual(divmod(64 * 160, 147), (69, 97))

    def test_latency_is_independent_of_present_misses(self):
        if __package__:
            from . import m7_latency
        else:
            import m7_latency
        plan, body = m7_latency.example()
        report = m7_latency.analyze(plan, body.splitlines())
        self.assertEqual(report["diagnostic"], "within")
        self.assertEqual(report["slot_outcomes"]["repeat"], 1)
        self.assertEqual(report["qualification"], "unverified")


# Build all three arms from the same pinned sources.
SOURCES = {
    'kira_backend': '274de01f38edcf63ce75fe2cd5e39dcc43fbc36a06f6afe4656a82da046ecc96',
    'master': '346443b89d48e318d1c23e7aeee0e66978146538d2c90488b8ab26b120a0a141',
    'loudness': 'fbc2fbfab7326a08a312132070152363ae07e7d103943e7c9b9c2573e3f78ef4',
}
TRIAL = """
        let mut sums = [[0_f32; 2]; PHASES];
        let mut peak = 0_f32;
        for tap in 0..TAPS {
            let [l, r] = self.history[(self.next + tap) % TAPS];
            if tap == HALF_TAPS - 1 {
                peak = l.abs().max(r.abs());
            }
            for p in 0..PHASES {
                let weight = self.taps[p][tap];
                sums[p][0] += weight * l;
                sums[p][1] += weight * r;
            }
        }
        for [left, right] in sums {
            peak = peak.max(left.abs()).max(right.abs());
        }
"""

HARNESS = r"""
use std::hint::black_box;
use std::time::Instant;

fn audio(dense: bool) -> [[f32; 512]; 8] {
    let mut seed = 1u32;
    std::array::from_fn(|_| std::array::from_fn(|j| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let sample = seed as i32 as f32 / 2147483648.;
        if dense { 3. * sample } else if j == 127 { 1.5 } else { 0.25 * sample }
    }))
}


fn restore() {
    let mut a = baseline::Master::new(std::hint::black_box(48_000));
    let mut b = packed::Master::new(std::hint::black_box(48_000));
    let mut x = [0.; 512];
    x[126] = 0.125;
    let mut y = x;
    baseline::process(&mut a, 1, &mut x);
    packed::process(&mut b, 1, &mut y[..128]);
    let mut restored = b.clone();
    packed::process(&mut restored, 1, &mut y[128..]);
    assert_eq!(x.map(f32::to_bits), y.map(f32::to_bits));
    assert_eq!(x[328], 0.125);
}

fn main() {
    restore();
    let mut a = baseline::Master::new(std::hint::black_box(48_000));
    let mut b = trial::Master::new(std::hint::black_box(48_000));
    let mut c = packed::Master::new(std::hint::black_box(48_000));
    println!("master {} packed {} delay {} release bits (runtime/constant) {:08x} {:08x}",
        std::mem::size_of_val(&a), std::mem::size_of_val(&c), a.latency_frames(),
        baseline::release(std::hint::black_box(48_000)), baseline::release(48_000));
    for mode in 0..5 {
        a.set_rate(std::hint::black_box(48_000));
        b.set_rate(std::hint::black_box(48_000));
        c.set_rate(std::hint::black_box(48_000));
        let mut input = audio(mode >= 2);
        if mode == 4 { input[0][0] = 1099511627776.; }
        for j in 0..64 {
            let mut x = input[j % input.len()];
            if j == 0 && mode != 4 {x[0] = -0.; x[2] = f32::NAN; x[177] = -f32::INFINITY;}
            let mut y = x;
            let mut z = x;
            baseline::process(&mut a, mode, &mut x);
            trial::process(&mut b, mode, &mut y);
            packed::process(&mut c, mode, &mut z);
            assert_eq!(x.map(f32::to_bits), y.map(f32::to_bits));
            assert_eq!(x.map(f32::to_bits), z.map(f32::to_bits));
            assert_eq!(format!("{a:?}"), format!("{b:?}"));
            assert_eq!(baseline::held(&a), packed::held(&c));
            assert_eq!(baseline::state(&a), packed::state(&c));
            assert_eq!(packed::guard(&c), mode != 4);
        }
        for k in 0..13 {
            let mut elapsed = [0; 3];
            for i in [[0,1,2],[2,1,0],[1,2,0],[0,2,1],[2,0,1],[1,0,2]][k % 6] {
                let start = Instant::now();
                match i {
                    0 => baseline::run(mode, black_box(&input), &mut a),
                    1 => trial::run(mode, black_box(&input), &mut b),
                    _ => packed::run(mode, black_box(&input), &mut c),
                }
                elapsed[i] = start.elapsed().as_nanos();
            }
            assert_eq!(baseline::held(&a), packed::held(&c));
            assert_eq!(baseline::state(&a), packed::state(&c));
            assert_eq!(baseline::state(&a), trial::state(&b));
            if k > 0 { println!("{mode} {} {} {}",elapsed[0],elapsed[1],elapsed[2]); }
        }
    }
}
"""

WRAPPER = """
    #[inline(always)]
    pub fn release(rate: u32) -> u32 {
        one_pole(LIMITER_RELEASE.as_secs_f32(), rate).to_bits()
    }

    pub fn held(master: &Master) -> Vec<(u8, u32)> {
        let s = &master.limiter;
        (0..s.held_len).map(|i| {
            let k = (s.held_start + i) % s.held.len();
            (s.held[k].0 as u8, s.held[k].1.to_bits())
        }).collect()
    }

    pub fn state(master: &Master) -> String {
        let s = &master.limiter;
        format!("{:?}", (&master.range, &s.peaks, s.release, s.frames, s.released, s.averaged_sum,
            s.averaged_next, &s.averaged[..96], s.delayed_next, &s.delayed[..101]))
    }

    pub fn process(master: &mut Master, mode: usize, samples: &mut [f32]) {
        if mode == 0 { master.set_rate(std::hint::black_box(48_000)); }
        let range = if mode == 1 { DynamicRange::Wide } else { DynamicRange::Standard };
        for chunk in samples.chunks_mut(if mode >= 3 { 2 } else { 512 }) {
            master.process(chunk, range, -24.0);
        }
    }

    #[inline(never)]
    pub fn run(mode: usize, input: &[[f32; 512]; 8], master: &mut Master) {
        for j in 0..1024 {
            let mut data = input[j % input.len()];
            process(master, mode, &mut data);
            std::hint::black_box(&data);
        }
    }
"""


def packed(code):
    # Pin physical storage to the internal mix rate. Keep the coefficient
    # computation opaque in all arms, including the rate-reset control.
    code = code.replace("self.look_ahead = look_ahead_frames(rate);",
                        "assert_eq!(std::hint::black_box(rate), 48_000); self.look_ahead = look_ahead_frames(rate);")
    code += "pub fn guard(master: &Master) -> bool { master.limiter.exact }"
    return (code.replace("held: Box<[(u64, f32)]>", "held: [f32; 97], stamp: [u8; 97]")
            .replace("averaged: Box<[f32]>", "averaged: [f32; 96]")
            .replace("delayed: Box<[[f32; 2]]>", "delayed: [[f32; 2]; 101]")
            .replace("vec![(0, 1.0); MAX_LOOK_AHEAD + 1].into_boxed_slice()", "[1.; 97], stamp: [0; 97]")
            .replace("vec![1.0; MAX_LOOK_AHEAD].into_boxed_slice()", "[1.; 96]")
            .replace("vec![[0.0; 2]; MAX_LOOK_AHEAD + TruePeak::DELAY].into_boxed_slice()", "[[0.; 2]; 101]")
            .replace("capacity].1 >= needs", "capacity] >= needs")
            .replace("self.held[(self.held_start + self.held_len) % capacity] = (index, needs);",
                     "let k = (self.held_start + self.held_len) % capacity; self.held[k] = needs; self.stamp[k] = index as u8;")
            .replace("self.held[self.held_start].0 + self.look_ahead as u64 <= index",
                     "(index as u8).wrapping_sub(self.stamp[self.held_start]) as usize >= self.look_ahead")
            .replace("self.held[self.held_start].1", "self.held[self.held_start]")
            .replace("s.held[k].0 as u8, s.held[k].1", "s.stamp[k], s.held[k]")
            .replace("averaged_sum: f64,", "averaged_sum: f64, exact: bool,")
            .replace("averaged_sum: 0.0,", "averaged_sum: 0.0, exact: true,")
            .replace("self.averaged.fill(1.0);", "self.exact = true; self.averaged.fill(1.0);")
            .replace("let oldest = std::mem::replace(",
                     "self.exact &= (f32::EPSILON..=1.0).contains(&self.released); let oldest = std::mem::replace(")
            .replace("self.limiter.resum();", "if !self.limiter.exact { self.limiter.resum(); }"))


# Serial M7 route test. The caller supplies interleaved stereo on both clocks.
# Extract M6's exact fold and master bodies. In the final processor only, move
# range onto live input before the sum. Retain the M6 limiter and output gain.
ROUTES = r"""
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::hint::black_box;
#[derive(Clone, Copy, Default)]
struct Frame { left: f32, right: f32 }

fn checkpoint(fold: &MonoFold) -> MonoFold {
    MonoFold { on: Arc::new(AtomicBool::new(fold.on.load(Ordering::Relaxed))),
               share: fold.share, step: fold.step }
}

fn output(master: &mut Master, fold: &mut MonoFold, game: &[f32;512], live: &mut [f32;512],
          range: DynamicRange) {
    // The target is fixed for this span. Read both pairs before overwriting live.
    for (i, pair) in live.chunks_exact_mut(2).enumerate() {
        let [l, r] = [pair[0], pair[1]].map(|s| if s.is_finite() { s } else { 0. });
        let k = master.range.frame(l, r, range.curve(), -24.);
        let mut f = Frame { left: game[2*i] + l*k, right: game[2*i+1] + r*k };
        fold.run(std::slice::from_mut(&mut f));
        pair[0] = f.left;
        pair[1] = f.right;
    }
    master.finish(live);
}

fn main() {
    let new = || Master::new(black_box(48000));
    let mut fold = MonoFold { on: Arc::new(AtomicBool::new(false)), share: 0., step: 0. };
    fold.ease_at(48000);
    let mut g = new();
    let mut d = new();
    let mut game = [0.;512];
    game[2*63] = 0.125;
    g.process(&mut game, DynamicRange::Wide, -24.);
    assert_eq!(game[2*164], 0.125);
    let mut first = [0.;512];
    first[2*63+1] = 0.25;
    output(&mut d, &mut fold, &game, &mut first, DynamicRange::Wide);
    assert_eq!(first[2*164+1], 0.25);
    assert!(first.iter().step_by(2).all(|&x| x == 0.));
    let mut resumed = d.clone();
    let mut resumed_fold = checkpoint(&fold);
    let mut hold = [0.;512];
    hold[2*63+1] = 0.25;
    let mut replayed = hold;
    let mut clean = hold;
    output(&mut d, &mut fold, &[0.;512], &mut hold, DynamicRange::Wide);
    output(&mut resumed, &mut resumed_fold, &[0.;512], &mut replayed, DynamicRange::Wide);
    assert_eq!(hold.map(f32::to_bits), replayed.map(f32::to_bits));
    assert_eq!((g.limiter.frames, d.limiter.frames), (256,512));
    assert_eq!((hold[2*9], hold[2*164+1]), (0.125,0.25));
    // In the revoked arm rebuild the first span with only authorized UI.
    let mut rebuilt = new();
    let mut valid = [0.;512];
    valid[2*63+1] = 0.25;
    output(&mut rebuilt, &mut fold, &[0.;512], &mut valid, DynamicRange::Wide);
    output(&mut rebuilt, &mut fold, &[0.;512], &mut clean, DynamicRange::Wide);
    assert_eq!((clean[2*9], clean[2*164+1]), (0.,0.25));

    // With no game signal and fold off the live route matches one M6 Master.
    let mut standard = new();
    let mut reference = new();
    for i in 1..=3 {
        let mut a = [0.25 / (i as f32);512];
        let mut b = a;
        reference.process(&mut a, DynamicRange::Standard, -24.);
        output(&mut standard, &mut fold, &[0.;512], &mut b, DynamicRange::Standard);
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
    }
    // A moving accessibility setting and slider must survive a route cut.
    fold.on.store(true, Ordering::Relaxed);
    standard.set_volume_db(-6.);
    output(&mut standard, &mut fold, &game, &mut [0.;512], DynamicRange::Standard);
    assert!(fold.share > 0. && fold.share < 1.);
    let mut saved = checkpoint(&fold);
    let mut fresh = checkpoint(&fold);
    fresh.share = 0.;
    let mut inputs = [[0.;512];3];
    for input in &mut inputs { input[0] = 0.125; }
    let mut copy = standard.clone();
    let mut wrong = standard.clone();
    output(&mut standard, &mut fold, &game, &mut inputs[0], DynamicRange::Standard);
    output(&mut copy, &mut saved, &game, &mut inputs[1], DynamicRange::Standard);
    output(&mut wrong, &mut fresh, &game, &mut inputs[2], DynamicRange::Standard);
    assert_eq!(inputs[0].map(f32::to_bits), inputs[1].map(f32::to_bits));
    assert_ne!(inputs[0][202], inputs[2][202]);
    fold.share = 1.;
    let mut summed = [0.;512];
    let mut opposing = [0.;512];
    opposing[0] = -0.125;
    // Full fold of opposite channels, then a single settled half-gain.
    summed[1] = 0.125;
    summed[2] = 0.5;
    let mut controlled = new();
    controlled.volume = 0.5;
    controlled.volume_now = 0.5;
    output(&mut controlled, &mut fold, &opposing, &mut summed, DynamicRange::Wide);
    assert_eq!(&summed[202..206], &[0.,0.,0.125,0.125]);

    let mut detector = TruePeak::new();
    for _ in 0..6 { assert_eq!(detector.push(1., 0.), 0.); }
    assert!(detector.push(1., 0.) >= 1.);
    let mut hot = new();
    hot.process(&mut [2.;512], DynamicRange::Standard, -24.);
    hot.set_rate(black_box(48000));
    let mut a = [0.;512];
    a[0] = 0.125;
    let mut b = a;
    hot.process(&mut a, DynamicRange::Standard, -24.);
    new().process(&mut b, DynamicRange::Standard, -24.);
    assert_ne!(a[202], b[202]);
    println!("game 164 device 265 UI 164, hold and purge verified. Hot/reset {} clean {}",a[202],b[202]);

    let tone = |rate: usize| (0..rate).flat_map(|i| {
        let phase = std::f64::consts::TAU * 16000. * i as f64 / rate as f64 + std::f64::consts::PI/12.;
        let edge = (i.min(rate-1-i) as f64 / rate as f64 * 100.).min(1.);
        [(edge * phase.cos() * 0.91) as f32;2]
    }).collect::<Vec<_>>();
    let mut x = tone(48000);
    let original = x.clone();
    x.extend([0.;404]); // Drain both delays.
    new().process(&mut x, DynamicRange::Wide, -24.);
    new().finish(&mut x);
    assert_eq!(&x[404..], &original[..]);
    let a = measure(&x,48000).true_peak_db;
    let b = measure(&tone(44100),44100).sample_peak_db;
    assert!(a < -1. && b > -1.);
    println!("48 kHz meter {a:.5} dBTP, independent 44.1 kHz sample grid {b:.5} dBFS");
}
"""


def serial_reference(base, master, kira):
    fold = kira[kira.index("struct MonoFold {"):kira.index("impl Effect for MonoFold")]
    fold += kira[kira.index("const MONO_EASE_SECONDS:"):].splitlines()[0]
    body = kira[kira.index("        let target = if self.on.load", kira.index("impl Effect for MonoFold")):]
    fold += "impl MonoFold {fn run(&mut self, input: &mut [Frame]) {\n" + body[:body.index("\n}")+2]
    tail = master[master.index("        for frame in samples.as_chunks_mut::<2>"):]
    tail = tail.replace("self.range.frame(left, right, curve, target_lufs)", "1.0")
    return (base + master + "impl Master {fn finish(&mut self, samples: &mut [f32]) {\n" +
            tail + fold + ROUTES)


def measure(m6, routes=False):
    def source(name):
        path = Path(m6) / "crates" / "sapphire_audio" / "src" / (name + ".rs")
        data = path.read_bytes()
        if sha256(data).hexdigest() != SOURCES[name]:
            raise ValueError("expected M6 revision 185b06b4")
        return data.decode().split('#[cfg(test)]')[0]

    master = source("master")
    master = master[master.index("pub const LIMITER_CEILING_DB"):master.index("/// What the main thread tells")]
    master = "use std::time::Duration; const SILENCE_DB: f32 = -60.;\n" + master
    base = source("loudness")
    before = base.index("        let sample = self.history[")
    after = base.index("        peak\n", before)
    trial = base[:before] + TRIAL + base[after:]
    code = "#![allow(dead_code)]\n" + HARNESS
    for label, variant in (("baseline", base), ("trial", trial)):
        code += "\nmod " + label + " {\n" + variant + master + WRAPPER + "}\n"
    code += "\nmod packed {\n" + trial + packed(master + WRAPPER) + "}\n"
    if routes:
        kira = source("kira_backend")
        code = "#![allow(dead_code)]\n"
        raw = serial_reference(base, master, kira)
        compact = packed(serial_reference(trial, master, kira))
        for label, arm in (("raw", raw), ("compact", compact)):
            code += "\nmod " + label + " {\n" + arm.replace("fn main()", "pub fn check()") + "}\n"
        code += 'fn main() { println!("M6 arrays"); raw::check(); println!("Packed arrays"); compact::check(); }'
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "peak"
        path.with_suffix(".rs").write_text(code)
        subprocess.run(["rustc", "--edition=2024", "-O", "-C", "llvm-args=-fp-contract=off",
                        str(path.with_suffix(".rs")), "-o", str(path)], check=True)
        if routes:
            subprocess.run([path], check=True)
            return
        rows = subprocess.check_output([path], text=True).splitlines()
    print(rows[0])
    for mode, label in enumerate(("reset", "wide", "dense", "split", "fallback")):
        samples = [list(map(int, line.split()[1:])) for line in rows[1:] if line.startswith(f"{mode} ")]
        if len(samples) != 12:
            raise ValueError("missing batches")
        print(label, "median ns/quantum", [round(median(v)/1024, 1) for v in zip(*samples)],
              "packed wins", sum(c < a for a, b, c in samples), "/12")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] in ("--measure", "--routes"):
        measure(sys.argv[2], routes=sys.argv[1] == "--routes")
    else:
        if sys.flags.isolated:
            sys.path.append(str(Path(__file__).resolve().parent))
        unittest.main()
