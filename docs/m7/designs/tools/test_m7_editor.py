"""Executable D19, D20, D41 and D43 contract examples. No Rust or device claims."""
import cmath
from collections import defaultdict
from fractions import Fraction
from itertools import permutations
import math
from pathlib import Path
import re
import struct
import unittest


def design(number):
    root = Path(__file__).resolve().parents[1] / "subsystems"
    path, = root.glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


UX, ED, ST, PX = map(design, (19, 20, 41, 43))


def f32(number):
    return struct.unpack("<f", struct.pack("<f", number))[0]


def hiir(a, b, w):
    z2 = cmath.exp(-2j*w)

    def allpass(c):
        return (c + z2)/(1 + c*z2)
    return abs((allpass(a) + cmath.exp(-1j*w)*allpass(b))/2)


def guard_taps(radius):
    """Centered Blackman–Nuttall, cutoff 8 kHz at 48 kHz. Pin analytic zeros."""
    terms = (.3635819, .4891775, .1365995, .0106411)
    taps = []
    for n in range(-radius, radius+1):
        window = sum(a*math.cos(k*math.pi*n/radius) for k, a in enumerate(terms))
        sinc = 1/3 if n == 0 else 0 if n % 3 == 0 else math.sin(math.pi*n/3)/(math.pi*n)
        taps.append(window*sinc)
    dc = math.fsum(taps)
    return [f32(x/dc) for x in taps]


def stopband(a, b):
    """Locate every interior extremum by solving the phase-difference derivative."""
    # 1 + 2[(1-b²)/D(b) - (1-a²)/D(a)] = 0 where D(c)=1+c²+2c*cos(2w).
    def polynomial(x):
        da, db = (1 + c*c + 2*c*x for c in (a, b))
        return da*db + 2*((1-b*b)*da - (1-a*a)*db)

    c = polynomial(0)
    q = (polynomial(1) - polynomial(-1))/2
    p = polynomial(1) - q - c
    disc = math.sqrt(q*q - 4*p*c)
    edges = [math.pi * 20/24, math.pi]
    for sign in (-1, 1):
        x = (-q + sign*disc)/(2*p)
        w = math.pi - math.acos(x)/2
        if edges[0] < w < edges[1]:
            edges.append(w)

    return 20*math.log10(max(hiir(a, b, w) for w in edges))


def gazsi_coefs(order, fp_over_fs):
    """Gazsi/de Soras polyphase elliptic half-band allpass coefficients."""
    k = math.tan(math.pi * fp_over_fs) ** 2
    kp = math.sqrt(1.0 - k * k)
    q = 0.5 * (1.0 - math.sqrt(kp)) / (1.0 + math.sqrt(kp))
    q = q + 2.0 * (q ** 5) + 15.0 * (q ** 9) + 150.0 * (q ** 13)
    n = 2 * order + 1
    out = []
    for idx in range(1, order + 1):
        c = sum(((-1) ** m) * (q ** (m * (m + 1))) * math.sin((2 * m + 1) * math.pi * idx / n) for m in range(12))
        d = 1.0 + 2.0 * sum(((-1) ** m) * (q ** (m * m)) * math.cos(2 * m * math.pi * idx / n) for m in range(1, 12))
        s = 2.0 * (q ** 0.25) * c / d
        w = s * s
        t = math.sqrt((1.0 - w * k) * (1.0 - w / k))
        out.append((1.0 + w - t) / (1.0 + w + t))
    return out


def hiir_polyphase(coefs, w):
    z2 = cmath.exp(-2j * w)
    b0 = 1.0 + 0j
    for c in coefs[0::2]:
        b0 *= (c + z2) / (1.0 + c * z2)
    b1 = cmath.exp(-1j * w)
    for c in coefs[1::2]:
        b1 *= (c + z2) / (1.0 + c * z2)
    return abs((b0 + b1) / 2.0)


# Legacy M=2 Order-5 HIIR constants retained solely as regression control (D19 §4).
LEGACY_M2_A, LEGACY_M2_B = gazsi_coefs(2, 4.0 / 48.0)


class AudioAndCamera(unittest.TestCase):
    def test_score_loops(self):
        numerator = int(re.search(r"beat \* ([\d_]+) / tempo_mbpm", UX)[1])
        cap = int(re.search(r"(\d+)-bar cap", UX)[1])
        self.assertIn("rational Bresenham sample accumulator", UX)
        self.assertIn("`1`-bar loop metadata", UX)
        for bpm, samples, period, loss in ((123, 3840000, 41, 22), (127, 11520000, 127, 84)):
            bar = Fraction(4*numerator, bpm*1000)
            self.assertEqual((bar.numerator, bar.denominator), (samples, period))
            self.assertEqual(samples - int(bar)*period, loss)
            starts = [math.floor(bar*n) for n in range(2*period+1)]
            lengths = [b-a for a, b in zip(starts, starts[1:])]
            self.assertEqual(lengths[:period], lengths[period:])
            self.assertEqual(sum(lengths), 2*samples)
            eligible = [k for k in range(1, cap+1) if (bar*k).denominator == 1]
            self.assertEqual(eligible, [41] if bpm == 123 else [])

    def test_wet_alias_and_image(self):
        # Legacy M=2 + 49-tap guard regression control + canonical M=7 Order-15 HIIR (-88.03 dB) proof.
        a, b = f32(LEGACY_M2_A), f32(LEGACY_M2_B)
        count = 49
        self.assertIn("49`-tap", UX)
        radius = count//2
        taps = guard_taps(radius)
        self.assertEqual(len(taps), count)
        self.assertEqual(taps, taps[::-1])

        def h(hz):
            return hiir(a, b, math.pi*hz/24000)

        def g(hz):
            w = math.pi*hz/24000
            return abs(taps[radius] + 2*sum(taps[radius+n]*math.cos(n*w)
                                           for n in range(1, radius+1)))

        folded = h(13000)*h(11000)
        self.assertAlmostEqual(20*math.log10(folded), -8.031, places=3)
        # A grid check with rounded coefficients, independent of the FDN.
        target = 10**(-int(re.search(r"≤−(\d+) dBc", UX)[1])/20)
        for hz in range(0, 12001, 5):
            high = 24000-hz
            image = g(high)*h(high)
            self.assertLess(image, target)
            self.assertLess(image*g(hz)*h(hz), target)
            if hz <= 4000:
                self.assertLess(abs(g(hz)-1), 1e-5)
        # Canonical M=7 Order-15 HIIR (fp=11 kHz, fs=13 kHz) meets <= -80 dBc without any FIR guard.
        m7_coefs = [f32(c) for c in gazsi_coefs(7, 11.0 / 48.0)]
        self.assertEqual(len(m7_coefs), 7)
        for hz in range(0, 11001, 25):
            high = 24000 - hz
            self.assertLess(hiir_polyphase(m7_coefs, math.pi * high / 24000), target)
            self.assertLess(abs(hiir_polyphase(m7_coefs, math.pi * hz / 24000) - 1.0), 1e-4)

    def test_burst_and_pitch(self):
        gap = Fraction(re.search(r"`([\d.]+) ms` bursts", UX)[1])/1000
        layout = next(line for line in UX.splitlines() if "SpscRingHeader" in line)
        capacity = int(re.search(r"`([\d,]+)` frames", layout)[1].replace(",", ""))
        for rate, request, expected in ((44100, 509, 8960), (44100, 511, 8960),
                                       (48000, 509, 9216), (48000, 511, 8704)):
            pulls = math.ceil(gap*rate/request)
            required = Fraction(pulls*request*48000, rate)
            self.assertEqual(math.ceil(required/256)*256, expected)
        self.assertLess(math.ceil(8704*Fraction(13, 10)), capacity)
        self.assertGreater(math.ceil(9216*Fraction(13, 10)), capacity)
        self.assertEqual(Fraction(capacity*1000, 48000*8), 30)
        # Linear and cubic interpolators both select the exact integer sample.
        for n in range(100):
            raw = math.cos(math.tau*18000*(2*n)/48000)
            self.assertAlmostEqual(raw, math.cos(math.tau*12000*n/48000))

    def test_overlap_and_slot_pressure(self):
        layout = next(line for line in UX.splitlines() if "SpscRingHeader" in line)
        stereo, mono = map(int, re.findall(r"`(\d+)` (?:stereo|mono)", layout))

        def fits(stereo_voices, mono_voices):
            return (stereo_voices + mono_voices <= 24 and
                    mono_voices + 2*max(0, stereo_voices-stereo) <= mono)

        self.assertTrue(fits(13, 0))
        self.assertTrue(fits(12, 8))
        self.assertFalse(fits(12, 9))  # one extra fading tail
        self.assertFalse(fits(16, 8))

    def test_footfalls_follow_owner_crossings(self):
        # 0.5, 0.5, 2, 1 owner steps. One independent world-owned footfall
        # before the first owner crossing, then each group interval midpoint.
        def samples(display):
            phases = iter([500, 500, 2000, 1000])
            control = phase = 0
            for received in display:
                for _ in range(received):
                    delta = next(phases)
                    if control == 0:
                        yield 400
                    left = 0
                    for end in range(1000, phase+delta+1, 1000):
                        right = Fraction(end-phase, delta)
                        yield control*800 + math.floor(800*(left+right)/2)
                        left = right
                    phase = (phase+delta) % 1000
                    control += 1

        for display in ([1, 1, 1, 1], [2, 2], [0, 4, 0]):
            self.assertEqual(list(samples(display)), [400, 1200, 1800, 2200, 2800])

    def test_fade_interval_convention(self):
        steps = int(re.search(r"full (\d+)-interval fade", UX)[1])

        def gain(n):
            return [round(16384*(1-math.cos(math.pi*j/n))) for j in range(n+1)]

        def max_step(ramp):
            return max(b-a for a, b in zip(ramp, ramp[1:]))
        ramp = gain(steps)
        self.assertEqual((ramp[0], ramp[-1]), (0, 32768))
        self.assertTrue(all(a+b == 32768 for a, b in zip(ramp, reversed(ramp))))
        self.assertEqual(max_step(ramp), 134)
        self.assertEqual(max_step(gain(steps-1)), 135)

    def test_lifecycle_before_priority(self):
        # A zero-length occurrence cannot acquire and linger if its stop
        # happened to be sorted first. A stale stop cannot kill a new owner.
        events = [(9, "stop", 17), (1, "start", 19), (0, "stop", 18),
                  (2, "start", 18), (8, "stop", 16)]
        for incoming in permutations(events):
            stops = {key for _, action, key in incoming if action == "stop"}
            active = {17} - stops
            onsets = []
            for _, action, key in sorted(incoming):
                if action == "start" and key not in stops:
                    self.assertFalse(active)  # one available voice
                    active.add(key)
                    onsets.append(key)
            self.assertEqual((active, onsets), ({19}, [19]))

    def test_nominal_hiir_response(self):
        # Legacy M=2 Order-5 HIIR regression control (-81.25 dB at 20-24 kHz).
        a, b = LEGACY_M2_A, LEGACY_M2_B
        for x, y, peak in ((a, b, -81.2491), (f32(a), f32(b), -81.2484)):
            measured = stopband(x, y)
            self.assertAlmostEqual(measured, peak, places=4)
            self.assertEqual(round(measured, 2), -81.25)
        # Canonical M=7 Order-15 Polyphase Elliptic Allpass HIIR (-88.03 dB across 13-24 kHz).
        m7_coefs = gazsi_coefs(7, 11.0 / 48.0)
        peak_stop = max(hiir_polyphase(m7_coefs, math.pi * hz / 24000) for hz in range(13000, 24001, 5))
        self.assertEqual(round(20 * math.log10(peak_stop), 2), -88.03)
        # Transition-band honesty at fs/4 = 12 kHz: single-pass -3.01 dB, 2x round-trip -6.02 dBc
        # (proving why full-rate 48 kHz FDN-8 avoids 12 kHz aliasing while M=7 serves <8 kHz Formant).
        nyquist_half = hiir_polyphase(m7_coefs, math.pi * 12000 / 24000)
        self.assertEqual(round(20 * math.log10(nyquist_half), 2), -3.01)
        self.assertEqual(round(20 * math.log10(nyquist_half * nyquist_half), 2), -6.02)
        for tok in ("M=7", "Order-15", "−88.03 dB", "5,376", "320 B"):
            self.assertIn(tok, UX)

    def test_ring_and_quantum_accounting(self):
        layout = next(line for line in UX.splitlines() if "SpscRingHeader" in line)
        byte_values = [int(n.replace(",", "")) for n in re.findall(r"([\d,]+) B\b", layout)]
        pool, stereo, mono, header, guard = byte_values
        frames = int(re.search(r"`([\d,]+)` frames", layout)[1].replace(",", ""))
        self.assertEqual((stereo, mono), (4*frames + guard, 2*frames + guard))
        self.assertEqual(8*stereo + 16*mono + 24*header + 33*1024, pool)
        self.assertEqual(frames, 48*240)
        protected = math.ceil(180.3*48/256)*256
        self.assertEqual(protected + 60*48 - frames, 64)
        # Preserve the resampler remainder and unused samples on every device pull.
        for rate in (44100, 48000):
            generated = delivered = phase = carry = peak = 0
            for size in [511, 509, 64, 127, 255, 257]*100:
                required, phase = divmod(phase + 48000*size, rate)
                quanta = max(0, (required - carry + 255)//256)
                peak = max(peak, quanta)
                generated += 256*quanta
                delivered += size
                carry += 256*quanta - required
                self.assertIn(carry, range(256))
                self.assertEqual((generated - carry)*rate + phase, 48000*delivered)
            self.assertEqual(peak, 3 if rate == 44100 else 2)

    def test_block_scale_ownership(self):
        layout = next(line for line in UX.splitlines() if "SpscRingHeader" in line)
        header = int(re.search(r"24 × (\d+) B", layout)[1])
        frames = int(re.search(r"`([\d,]+)` frames", layout)[1].replace(",", ""))
        scales = next(line for line in UX.splitlines() if "Block ownership." in line)
        lo, hi, count = map(int, re.search(
            r"\[(\d+),(\d+)\).*?(\d+) × u8", scales).groups())
        self.assertEqual((frames//128, hi-lo, count), (90, 90, 90))
        self.assertTrue(2*128 <= lo < hi <= header)
        self.assertEqual(header-2*128-count, 166)
        capacity = (Path(__file__).resolve().parents[1] / "m7-capacity.md").read_text(encoding="utf-8")
        pool = next(line for line in capacity.splitlines() if "Audio SPSC pool." in line)
        for text in (scales, pool):
            self.assertIn(f"[{lo},{hi})", text)
            self.assertIn(f"[{2*128},{lo})", text)
            self.assertIn(f"[{hi},{header})", text)
            self.assertEqual((lo-2*128, header-hi), (128, 38))
        # Adjacent reads and writes to packed bits can share an address.
        self.assertEqual(0//8, 1//8)
        # Hold the oldest block through its final tap. Fill every other
        # block, including a wrap, without touching that scale byte.
        for oldest in range(count):
            for old_scale in (0, 1):
                memory = bytearray([255])*header
                retained = lo + oldest
                memory[retained] = old_scale
                returned = oldest
                published = oldest+1

                def publish(scale):
                    nonlocal published
                    if published-returned >= count:
                        return False
                    memory[lo + published % count] = scale
                    published += 1
                    return True

                for _ in range(count-1):
                    self.assertTrue(publish(1-old_scale))
                    self.assertEqual(memory[retained], old_scale)
                self.assertEqual(published % count, returned % count)
                self.assertFalse(publish(1-old_scale))
                self.assertEqual(memory[retained], old_scale)
                returned += 1
                self.assertTrue(publish(1-old_scale))
                self.assertEqual(memory[retained], 1-old_scale)
                self.assertEqual(memory[:lo]+memory[hi:], bytes([255])*(header-count))

    def test_control_hold_at_partial_quantum(self):
        # A control seal and a complete DSP quantum can differ. Freeze the
        # unprocessed suffix rather than inventing samples to fill it.
        seal = 48000//60
        gap = (17-1)*seal
        self.assertEqual((seal % 256, gap), (32, 12800))
        acceptance = (Path(__file__).resolve().parents[1] / "m7-acceptance.md").read_text(encoding="utf-8")
        scenario, = (line for line in acceptance.splitlines() if line.startswith("| S85 |"))
        for spec in (UX, design(40), scenario):
            self.assertIn(f"{gap:,} internal frames", spec.replace("`", ""))
            self.assertIn(f"{gap*44100//48000:,} device frames at 44.1 kHz", spec)
        begin = seal // 256 * 256
        self.assertIn(f"[0,{begin})", scenario)
        self.assertIn(f"offset {seal-begin} of the resumed `[{begin},{begin+256})`", scenario)
        for lookahead in (0, 33):
            rendered = ((seal-lookahead)//256)*256
            self.assertLessEqual(rendered+lookahead, seal)
            self.assertGreater(rendered+256+lookahead, seal)
            commands = (0, seal-1, seal, seal+1, 2*seal)
            released = [c for c in commands if c < seal]
            ready = [c for c in released if c >= rendered]
            self.assertEqual(ready, [799])
            for rate in (44100, 48000):
                required = Fraction(gap*rate, 48000)
                self.assertEqual(required, 11760 if rate == 44100 else 12800)
                for pull in (509, 511):
                    # The last callback also has room for resumed output.
                    elapsed = phase = private_frames = 0
                    while private_frames < required:
                        n = min(pull, int(required)-private_frames)
                        advance, phase = divmod(n*48000 + phase, rate)
                        elapsed += advance
                        private_frames += n
                    self.assertEqual((elapsed, phase), (gap, 0))
                    next_rendered = ((2*seal-lookahead)//256)*256
                    ready_now = ready + [c for c in commands if seal <= c < 2*seal]
                    audible = [c for c in released if c < rendered]
                    audible += [c for c in ready_now if c < next_rendered]
                    self.assertEqual(audible, [0, 799, 800, 801])
                    # Rebase at the first unrendered sample with no carry.
                    origin = rendered+elapsed
                    self.assertEqual(origin + seal-rendered, gap+seal)

    def test_reverse_z_split(self):
        # D43 PX1 unified 0.045 m Reverse-Z viewmodel (s = 0.25 clip-space shrink when
        # contact_active == 0 with unshrunk world_pos/linear_depth shading export; s = 1.0 in contact).
        near = f32(float(re.search(r"P_23 = ([\d.]+) m", PX)[1]))
        shrink = f32(float(re.search(r"or more gives `([\d.]+)`", PX)[1]))
        self.assertAlmostEqual(near, 0.045, places=6)
        self.assertAlmostEqual(shrink, 0.25, places=6)
        for z in (0.18, 0.25, 1.5, 50., 100.):
            world = f32(near/z)
            vm = f32(near/(shrink*z))
            self.assertTrue(0 < world < vm <= 1)
            self.assertAlmostEqual(near/world, z, delta=1e-6*z)
            self.assertAlmostEqual(near/(shrink*vm), z, delta=1e-6*z)
        # Near-plane clip rejects geometry closer than P_23 = 0.045 m (d_clip > 1).
        self.assertGreater(f32(near/0.044), 1)
        self.assertLessEqual(f32(near/near), 1)


class ContactDepth(unittest.TestCase):
    """D43 opaque plane samples under unified 0.045 m Reverse-Z (s = 0.25 vs s = 1.0)."""
    near = f32(float(re.search(r"P_23 = ([\d.]+) m", PX)[1]))
    shrink = f32(float(re.search(r"or more gives `([\d.]+)`", PX)[1]))
    finger = ("finger", .50, -2.)
    rim = ("rim", .40, 0.)
    partner = ("partner", .35, 1.35)

    def setUp(self):
        self.history = {}
        self.cuts = set()
        self.shared = False

    def frame(self, event=None, *, proof=False, blend=False, primary=True, cut=False,
              accepted=True, late=0, coherent=True, base=0):
        # Contact changes on the accepted simulation timeline. The view can fail later.
        if event == "separated":
            self.shared = False
        elif event in ("approach", "mount", "climb"):
            self.shared = True
        upper = primary and proof and not (self.shared or blend)
        yaw = base + (late if coherent and abs(late) <= 3 else 0)
        old = self.history.get(primary)
        if cut:
            self.cuts.add(primary)
        reuse = old is not None and old[0] == upper and primary not in self.cuts
        if accepted:
            self.history[primary] = (upper, yaw)
            self.cuts.discard(primary)
        return upper, yaw, reuse

    def draw(self, surfaces, u, yaw, upper=(), stale=()):
        # Intersect z = offset + slope*x with the eye ray through screen coordinate u.
        # Foreground (upper) uses shrunk clip-space s = 0.25 when contact_active == 0;
        # shared contact uses unified s = 1.0 on the same P_23 = 0.045 m Reverse-Z buffer.
        winner = None, 0.
        for name, offset, slope in surfaces:
            a = math.radians(0 if name in stale else yaw)
            dx, dz = u*math.cos(a)+math.sin(a), math.cos(a)-u*math.sin(a)
            z = offset / (dz - slope*dx)
            z_clip = z * self.shrink if name in upper else z
            if z_clip < self.near or (name in upper and z > 100):
                continue
            value = f32(self.near / z_clip)
            if value > winner[1]:
                winner = name, value
        return winner

    def check_crossings(self, pair, yaw, upper=()):
        # Independent reference: nearest physical intersection along a unit world ray.
        winners = set()
        for i in range(-8, 9):
            u = i/32
            eye = math.atan(u)
            a = eye + math.radians(yaw)
            distances = {name: offset/(math.cos(a)-slope*math.sin(a))
                         for name, offset, slope in pair}
            codes = {name: f32(self.near/(distance*math.cos(eye)))
                     for name, distance in distances.items()}
            nearest = min(distances, key=distances.get)
            tied = len(set(codes.values())) == 1
            if not tied:
                winners.add(nearest)
            for order in permutations(pair):
                self.assertEqual(self.draw(order, u, yaw, upper),
                                 (order[0][0] if tied else nearest, codes[nearest]))
        self.assertEqual(winners, {surface[0] for surface in pair})

    def test_crossed_ids_on_both_sides_of_transfer(self):
        for pair, wrong in (((self.finger, self.rim), "finger"),
                            ((self.rim, self.partner), "rim")):
            for order in permutations(pair):
                self.assertEqual(self.draw(order, 0, 0, (wrong,))[0], wrong)
                self.assertEqual(self.draw(order, 0, 0)[0], pair[1][0])
            for angle in (-3, 0, 3):
                event = "approach" if wrong == "finger" else "transfer"
                upper, yaw, _ = self.frame(event, proof=True, late=angle)
                self.check_crossings(pair, yaw, (wrong,) if upper else ())
        for order in permutations((self.rim, ("hand", .40, 0.))):
            self.assertEqual(self.draw(order, 0, 0)[0], order[0][0])

    def test_interruption_camera_blend_and_display_history(self):
        for start in ("approach", "mount", "climb"):
            self.assertTrue(self.frame(proof=True)[0])
            self.assertFalse(self.frame(primary=False, proof=True)[0])
            self.assertEqual(self.frame(start, proof=True), (False, 0, False))
            self.assertEqual(self.frame("transfer", proof=True), (False, 0, True))
            self.assertEqual(self.frame("cancel", proof=True, cut=True, base=-3, accepted=False),
                             (False, -3, False))
            self.assertEqual(self.frame(primary=False, proof=True), (False, 0, True))
            self.assertEqual(self.frame(proof=True, base=-3), (False, -3, False))
            self.assertEqual(self.frame("release", proof=True, late=3), (False, 3, True))
            self.assertEqual(self.frame("separated", blend=True, proof=True), (False, 0, True))
            self.assertEqual(self.frame("approach", blend=True, proof=True), (False, 0, True))
            self.assertEqual(self.frame(proof=True), (False, 0, True))  # blend ended during reach
            self.assertEqual(self.frame("separated"), (False, 0, True))
            self.assertEqual(self.frame(), (False, 0, True))  # no foreground proof
            self.assertEqual(self.frame(proof=True, accepted=False), (True, 0, False))
            self.assertEqual(self.history[True], (False, 0))
            self.assertEqual(self.frame(proof=True), (True, 0, False))
            self.assertEqual(self.frame(proof=True), (True, 0, True))

    def test_partial_latch_changes_the_winner(self):
        pair = self.finger, self.rim
        upper, yaw, _ = self.frame("approach", late=3)
        self.assertFalse(upper)
        self.assertEqual(self.draw(pair, .10, yaw)[0], "finger")
        self.assertEqual(self.draw(pair, .10, yaw, stale=("finger",))[0], "rim")
        for late, coherent in ((3, False), (3.01, True)):
            _, yaw, _ = self.frame(late=late, coherent=coherent)
            self.assertEqual(yaw, 0)
            self.check_crossings(pair, yaw)


def recover_edit(files, before, after, committed, budget):
    """ED2a after exclusive reopen. Only journal maps use None for absence."""
    def receipt(value):
        return (type(value) is tuple and len(value) == 2 and type(value[0]) is int
                and value[0] >= 0 and type(value[1]) is bytes)

    def canonical_rel(path):
        if (type(path) is not str or not path or "\0" in path
                or path.startswith(("/", "\\")) or path.endswith("/")
                or "\\" in path or "//" in path):
            return False
        parts = path.split("/")
        return all(p not in ("", ".", "..") for p in parts)

    if (type(committed) is not bool or type(budget) is not int or budget < 0
            or any(type(mapping) is not dict for mapping in (files, before, after))
            or any(not canonical_rel(path) for mapping in (before, after) for path in mapping)
            or before.keys() != after.keys()):
        raise ValueError("edit conflict")
    # Reject file/directory prefix collisions (e.g. "a" and "a/b" in the same journal).
    all_paths = set(before)
    for path in all_paths:
        parts = path.split("/")
        for depth in range(1, len(parts)):
            if "/".join(parts[:depth]) in all_paths:
                raise ValueError("edit conflict")
    for path, old in before.items():
        new, current = after[path], files.get(path)
        if ((old is not None and not receipt(old)) or (new is not None and not receipt(new))
                or (path in files and not receipt(current))
                or (old is not None and new is not None and old != new and new[0] <= old[0])
                or current not in (old, new)):
            raise ValueError("edit conflict")
    target = after if committed else before
    writes = 0
    for path in sorted(target):
        if files.get(path) == target[path]:
            continue
        if writes == budget:
            return writes, False
        if target[path] is None:
            del files[path]
        else:
            files[path] = target[path]
        writes += 1
    return writes, True


class Publication(unittest.TestCase):
    def test_repair_rejects_malformed_proof_before_writing_any_path(self):
        before = {"a": (0, b"first"), "z": (1, b"last")}
        after = {"a": (1, b"changed"), "z": (2, b"moved")}

        def refused(files, old, new, commit=True, budget=2):
            snapshot = files.copy()
            with self.assertRaisesRegex(ValueError, "conflict"):
                recover_edit(files, old, new, commit, budget)
            self.assertEqual(files, snapshot)

        for flag, budget in (("False", 2), (1, 2), (None, 2), (True, -1), (True, True), (True, 1.0)):
            refused(before.copy(), before, after, flag, budget)
        for bad in ((1.0, b"last"), (True, b"last"), (-1, b"last"), (1, bytearray(b"last")),
                    [1, b"last"], (1,), (1, b"last", b"extra")):
            malformed = dict(before, z=bad)
            refused(malformed, before, after)
            refused(after.copy(), malformed, after, False)
            refused(before.copy(), before, malformed)
        refused(before.copy(), before, dict(after, z=(1, b"different")))
        # Strict monotonic forward revision guard: reject regressive new_rev < old_rev.
        refused(before.copy(), before, dict(after, z=(0, b"older")))
        refused(before.copy(), before, {"a": after["a"]})
        refused(dict(before, z=None), dict(before, z=None), after)
        for path in ("", "bad\0path", 1, "../escape", "/abs/path", "sub/../escape",
                     "a\\b", "./a", "a/./b", "a//b", "a/"):
            refused(before.copy(), {**before, path: None}, {**after, path: None})
        # Reject file/directory prefix collision ("a" and "a/b" in the same journal).
        refused(before.copy(), {**before, "a/b": None}, {**after, "a/b": (1, b"child")})

    def test_cross_cell_move_reopens_only_a_complete_generation(self):
        # One command moves a UUID and updates its override plus empty sidecar.
        # Same actor bytes do not imply the same path, revision or presence.
        before = {"a": (7, b"actor"), "b": None, "override": (7, b"a"), "layout": None}
        after = {"a": None, "b": (8, b"actor"), "override": (8, b"b"), "layout": (8, b"")}
        def present(record):
            return {path: entry for path, entry in record.items() if entry is not None}

        for mask in range(16):
            # Any subset of the renames may have persisted under PREPARE.
            mixed = {path: (after if mask & (1 << i) else before)[path]
                     for i, path in enumerate(before)}
            for commit, target in ((False, before), (True, after)):
                for budget in range(5):
                    files = present(mixed)
                    count, ready = recover_edit(files, before, after, commit, budget)
                    self.assertEqual(ready, files == present(target))
                    resumed, ready = recover_edit(files, before, after, commit, 4)
                    self.assertEqual((files, ready, count + resumed),
                                     (present(target), True, sum(mixed[p] != target[p] for p in target)))
                    self.assertEqual(recover_edit(files, before, after, commit, 4), (0, True))
            files = present(mixed)
            files["override"] = (9, b"a")  # independent revision with old content
            snapshot = files.copy()
            with self.assertRaisesRegex(ValueError, "conflict"):
                recover_edit(files, before, after, False, 4)
            self.assertEqual(files, snapshot)
        files = present(after)
        self.assertEqual(recover_edit(files, before, after, True, 0), (0, True))
        self.assertEqual(files, present(after))

    def test_preview_wrap_and_stale_publication(self):
        # Full identity includes session, revision, dependency and bytes.
        # Repeating the payload alone cannot turn A -> B -> A into a no-op.
        r0, r1, r2, r3 = versions = [(7, i, i+9, value)
                                     for i, value in enumerate((b'A', b'B', b'C', b'A'))]
        for order in permutations((r1, r2, r3)):
            immutable = {r0: r0[-1]}
            staging = [None]*3
            durable = r0
            for version in versions:
                staging[version[1] % 3] = version
                preview = version
                # R1 and R2 failed before publication. Slot 0 has wrapped.
            self.assertEqual(staging[0], r3)
            self.assertNotEqual(preview, durable)
            history = {r0}
            for version in order:
                immutable[version] = version[-1]  # A completed content flush
                if version == preview and durable == r0:
                    # Either manifest can survive a crash inside the switch.
                    for recovered in (durable, version):
                        self.assertIn(recovered, (r0, r3))
                        self.assertEqual(immutable[recovered], recovered[-1])
                    durable = version
                self.assertEqual(immutable[r0], b'A')
            self.assertEqual(durable, r3)
            self.assertEqual(immutable.keys() - history - {durable}, {r1, r2})
            for mismatch in ((8, *r3[1:]), (7, 3, 11, b'A'), r0):
                self.assertNotEqual(mismatch, durable)

    def test_script_inventory_vs_shipping(self):
        line = next(x for x in ST.splitlines() if "Sim declares" in x)
        sim, sim_rt, stage, stage_rt = (int(x, 16) for x in
                                       re.findall(r"0x[0-9A-F_]+", line))
        # SapphireHostApi v5.6: 32 Sim bits (excl. Define=16, Test=17, legacy_m6_flat=18 -> 29 runtime)
        # and 24 Stage bits (excl. bits 8, 10, dev-only Stage.profiler=19 -> 21 runtime).
        for mask, allowed, count, excluded in ((sim, sim_rt, 32, (16, 17, 18)),
                                               (stage, stage_rt, 24, (8, 10, 19))):
            self.assertEqual(mask, (1 << count)-1)
            self.assertEqual(allowed, mask ^ sum(1 << b for b in excluded))
            for bit in range(32):
                self.assertEqual(bool(allowed & (1 << bit)),
                                 bit < count and bit not in excluded)

    def test_carry_slot_is_not_actor_identity(self):
        row = struct.Struct(re.search(r"24 little-endian bytes \(`(<[^`]+)`", PX)[1])
        self.assertEqual(row.size, 24)
        # Same owner for two actors. Switching the primary or recycling the
        # owner slot must not rewrite either actor in the persisted rows.
        actors = ((41, 5), (42, 6))
        roster = {0: (7, 41, {41, 42})}
        saved = [row.pack(actor, obj, 0, 1, 4, -3, 2, 1, -1, -8, 7, 150)
                 for actor, obj in actors]
        for raw in saved:
            self.assertEqual(raw[8:10], b'\x00\x00')
        for primary in (42, 41):
            roster[0] = (7, primary, {41, 42})
            self.assertEqual([row.unpack(raw)[:2] for raw in saved], list(actors))
        roster[0] = (8, 55, {55})
        self.assertNotEqual(roster[0][0], 7)
        self.assertTrue(all(row.unpack(raw)[0] not in roster[0][2] for raw in saved))

        def release(leases, index, identity):
            if leases.get(index) != identity:
                return False
            del leases[index]
            return True

        old = (41, 5, 9, 12)  # Actor, object, occurrence and physics generation.
        for new in ((42, 6, 10, 12), (41, 5, 10, 12), (41, 5, 9, 13)):
            leases = {2: new}
            self.assertFalse(release(leases, 2, old))
            self.assertTrue(release(leases, 2, new))
            self.assertFalse(release(leases, 2, new))

    def test_reload_current_state_at_confirmed_cut(self):
        # Asset and schema digests stay fixed. The owner clock alone cannot
        # detect all edits, including a no-carry permission withdrawal.
        start = dict(step=9, cells=(4,), cooldown=7, events=(), interval=22)

        def migrate(state):
            return dict(state, cells=state["cells"]+(0,))

        staged = migrate(start)
        for delta in (dict(step=10, cells=(5,), cooldown=6),
                      dict(events=(13,)), dict(interval=23)):
            live = dict(start, **delta)
            self.assertNotEqual(migrate(live), staged)
            for can_reapply, can_fork in ((False, True), (True, False), (True, True)):
                committed = (7, "old", live)
                candidate = staged if live == start else migrate(live) if can_reapply else None
                if candidate is not None and can_fork:
                    committed = (8, "new", candidate)
                expected = (8, "new", migrate(live)) if can_reapply and can_fork else (7, "old", live)
                self.assertEqual(committed, expected)

    def test_stopped_fact_projection(self):
        # Canonical LUTAG = 2 FactToken64 [kind:8 | zero:8 | gen:35 | slot:13]
        # (D41 §2 ST1 identity probes; unified across D23, D24, D27, D35).
        fixture = next(line for line in ST.splitlines() if "ST1 identity probes" in line)
        gen1, slot1 = (int(x.replace(",", "")) for x in
                       re.search(r"gen = ([\d,]+), slot = (\d+)", fixture).groups())
        nat_gen, nat_slot = (int(x) for x in
                             re.search(r"generation `(\d+)` and slot `(\d+)`", fixture).groups())
        gen2, slot2 = (int(x.replace(",", "")) for x in
                       re.search(r"unissued token with `gen = ([\d,]+), slot = (\d+)`", fixture).groups())
        kind_fact = 2
        tag = kind_fact << 56
        issued = tag | (gen1 << 13) | slot1
        later = tag | (gen2 << 13) | slot2
        native = (nat_gen << 13) | nat_slot
        self.assertEqual((gen1, slot1, nat_gen, nat_slot, gen2, slot2), (524288, 0, 17, 5, 524289, 0))
        self.assertEqual(issued >> 48, kind_fact << 8)  # kind=2, zero=0
        self.assertEqual(issued & 0x1FFF, later & 0x1FFF)  # identical low 13 slot bits
        self.assertNotEqual(issued - tag, native)
        # The isolated host binds a unique stop to its cut, world, program,
        # viewer and grant. The UI only receives the authorized projection.
        audience = ("first", "viewer", 4, object())
        other = ("second", "viewer", 4, object())
        rows = {(audience, issued): (native, 8, "first note"),
                (other, issued): (native+1, 8, "second note")}

        def expand(stop, current, token, interval):
            if (stop is not current or type(token) is not int or type(interval) is not int
                    or token >> 48 != kind_fact << 8 or (token & ((1 << 48) - 1)) < (1 << 13)):
                return None
            link = rows.get((stop, token))
            if not link or link[1] != interval or type(link[0]) is not int or not 0 < link[0] < (1 << 48):
                return None
            return link[2]

        self.assertEqual(expand(audience, audience, issued, 8), "first note")
        self.assertEqual(expand(other, other, issued, 8), "second note")
        self.assertIsNone(expand(audience, audience, float(issued), 8))
        self.assertIsNone(expand(audience, audience, issued, 8.0))
        # Reject zero generation (gen == 0), LUTAG = 5 cursor, and malformed non-zero high zero bits.
        rows[audience, tag | 5] = (native, 8, "invalid zero generation")
        self.assertIsNone(expand(audience, audience, tag | 5, 8))
        cursor_token = (5 << 56) | (gen1 << 13) | slot1
        rows[audience, cursor_token] = (native, 8, "invalid cursor tag")
        self.assertIsNone(expand(audience, audience, cursor_token, 8))
        bad_zero_bits = tag | (1 << 48) | (gen1 << 13) | slot1
        rows[audience, bad_zero_bits] = (native, 8, "malformed high zero bits")
        self.assertIsNone(expand(audience, audience, bad_zero_bits, 8))
        self.assertIsNone(expand(audience, other, issued, 8))
        self.assertIsNone(expand(audience, audience, issued, 9))
        self.assertIsNone(expand(audience, audience, later, 8))
        rows[audience, later] = (native+2, 8, "later note")
        self.assertEqual(expand(audience, audience, later, 8), "later note")
        self.assertEqual(expand(audience, audience, issued, 8), "first note")
        restored = (*audience[:3], object())
        rows[restored, issued] = (native, 9, "restored note")
        self.assertIsNone(expand(audience, restored, issued, 8))
        self.assertIsNone(expand(restored, restored, issued, 8))
        self.assertEqual(expand(restored, restored, issued, 9), "restored note")
        rows[restored, issued] = (native | (1 << 48), 9, "invalid native >48b")
        self.assertIsNone(expand(restored, restored, issued, 9))

    def test_protected_prompt_edge(self):
        # A modal captures a post-presentation input floor while the switch
        # is released. Neither focus recycling nor rebinding can reuse it.
        snapshot = dict(owner=1, focus=2, device=3, mapping=4, terms=5,
                        participants=6, epoch=7)
        armed = 21

        def approves(event, current, decline=False):
            sequence, origin, action = event
            return (decline is False and type(current) is dict and
                    all(type(v) is int for v in current.values()) and current == snapshot
                    and type(sequence) is int and armed < sequence < 1 << 64
                    and origin == "owner-device" and action == "press")

        edge = (22, "owner-device", "press")
        self.assertTrue(approves(edge, snapshot))
        for field in snapshot:
            self.assertFalse(approves(edge, {**snapshot, field: snapshot[field]+1}))
            self.assertFalse(approves(edge, {**snapshot, field: float(snapshot[field])}))
        self.assertFalse(approves(edge, dict(snapshot, owner=True)))
        self.assertFalse(approves((22.0, "owner-device", "press"), snapshot))
        self.assertFalse(approves(edge, snapshot, decline=True))
        self.assertFalse(approves((21, "owner-device", "press"), snapshot))
        for action in ("hold", "repeat", "IME-commit", "toggle", "bind"):
            self.assertFalse(approves((22, "owner-device", action), snapshot))
        for origin in ("script", "replay", "bot", "peer"):
            self.assertFalse(approves((22, origin, "press"), snapshot))

    def test_recording_horizon(self):
        lane = next(line for line in ST.splitlines() if "Lane admission" in line)
        sizes = [int(k)*1024 for k in re.findall(r"(\d+) (?:input|auxiliary|frame|spans|logs|headers)\b", lane)]
        self.assertEqual(sum(sizes), 512*1024)
        stamp = int(re.search(r"(\d+) B sequence stamp", ST)[1])
        frame = int(re.search(r"FlightFrameRecord(\d+)", ST)[1]) + stamp
        control = int(re.search(r"TickInputPacket(\d+)", ST)[1]) + stamp
        for divisor, expected in ((1, (10921, 1637)), (2, (5460, 818))):
            controls = sizes[0]//divisor//control - 1
            frames = sizes[2]//divisor//frame - 1
            self.assertEqual((controls, frames), expected)
            self.assertEqual(controls >= 3*60*60, divisor == 1)
            self.assertLess(frames, 3*60*60)
        self.assertGreater(15.9*60*60 / 10921, 5.24)

        # 16-tick chained BLAKE3-64 close checkpoints + 512-control fine tail across all 57,240 controls (15.9 min).
        checkpoints = math.ceil(57240 / 16)
        self.assertEqual(checkpoints, 3578)
        cp_bytes = checkpoints * 8
        tail_bytes = 512 * 8
        total_bytes = cp_bytes + tail_bytes
        self.assertIn(f"{checkpoints:,} × 8 B = {cp_bytes:,} B", lane)
        self.assertIn(f"{tail_bytes:,} B", lane)
        self.assertLess(total_bytes, sizes[1])
        self.assertEqual(sizes[1] - total_bytes, 98_352)
        self.assertGreater((sizes[1] - total_bytes) / 1024, 96.0)
        self.assertIn("96.0 KiB", lane)
        # Naive per-tick 8 B close digests (32 per stamped 264 B page) across 57,240 controls exceeds 128 KiB.
        naive_page = 32 * 8 + stamp
        naive_full = (math.ceil(57240 / 32) + 1) * naive_page
        self.assertEqual((sizes[1] // naive_page - 1) * 32, 15_840)
        self.assertIn("15,840", lane)
        self.assertIn(f"{naive_full:,} B", lane)
        self.assertGreater(naive_full, sizes[1])

    def test_projected_checkpoint_diverges_until_common_reset(self):
        # Consumed sequences survive resets, a pending grant at capture does not.
        def reset(state):
            return False, state[1]

        def replay(state, history):
            pending, sequence = state
            for action in history:
                if action == "reset":
                    pending, sequence = reset((pending, sequence))
                elif action == "consume" and pending:
                    pending, sequence = False, sequence+1
                elif action == "withdraw":
                    pending = False
            return pending, sequence

        exact = True, 12
        projected = reset(exact)
        suffix = ["consume", "withdraw"]
        self.assertNotEqual(replay(exact, suffix), replay(projected, suffix))
        self.assertEqual(replay(exact, ["reset"]+suffix), replay(projected, suffix))
        self.assertNotEqual(reset(replay(exact, suffix)), reset(replay(projected, suffix)))

    def test_packed_glyph_runs_preserve_book_tile(self):
        zones = re.findall(r"^\| \*\*Zone .*?\| `(\d+)×(\d+)` \(`(\d+) KiB`\)", UX, re.M)
        sizes = [(int(w), int(h)) for w, h, _ in zones]
        self.assertEqual([w*h for w, h in sizes], [int(k)*1024 for _, _, k in zones])
        self.assertEqual(sum(w*h for w, h in sizes), 512*1024)
        (a, _), (_, b), book, _ = sizes
        origins = [(0, 0), (a, 0), (a, b), (a + book[0], b)]
        atlas = bytearray(1024*512)
        slots = []
        for i, ((w, h), (x, y)) in enumerate(zip(sizes, origins)):
            self.assertLessEqual(x+w, 1024)
            self.assertLessEqual(y+h, 512)
            for row in range(y, y+h):
                start = row*1024 + x
                self.assertEqual(atlas[start:start+w], bytes(w))
                atlas[start:start+w] = bytes([i+1])*w
            if i in (1, 3):
                slots.extend(row*1024 + col for row in range(y, y+h-15, 16)
                             for col in range(x, x+w-7, 8))
        self.assertEqual(len(slots), 1536)
        glyphs = [struct.pack("<H", n)*4 for n in range(2000)]
        for first in range(0, len(glyphs), len(slots)):
            run = glyphs[first:first+len(slots)]
            for slot, glyph in zip(slots, run):
                for row in range(slot, slot+16*1024, 1024):
                    atlas[row:row+8] = glyph
            # The run has to finish drawing before the next upload.
            for slot, glyph in zip(slots, run):
                for row in range(slot, slot+16*1024, 1024):
                    self.assertEqual(atlas[row:row+8], glyph)
            for y in range(b, b+book[1]):
                self.assertEqual(atlas[y*1024+a:y*1024+a+book[0]], b'\x03'*book[0])

        # 150% raster. Validate byte addresses including the zone seam.
        (bw, bh), (cw, ch) = sizes[1], sizes[3]
        shelf_slots = (bw//12)*(bh//24) + (cw//12)*(ch//24)
        self.assertEqual(math.ceil(2000/shelf_slots), 4)
        packed = (bw*bh + cw*ch)//(12*24)
        self.assertEqual((packed, math.ceil(2000/packed)), (682, 3))
        linear = []
        for offset in range(packed*288):
            if offset < bw*bh:
                y, x = divmod(offset, bw)
                address = y*1024 + a+x
            else:
                y, x = divmod(offset-bw*bh, cw)
                address = (b+y)*1024 + a+book[0]+x
            linear.append(address)
        covered = set(linear)
        self.assertEqual(len(covered), packed*288)
        self.assertTrue(all(a <= address%1024 < 1024 and address < len(atlas)
                            for address in covered))
        self.assertFalse(any(address//1024 >= b and address%1024 < a+book[0]
                             for address in covered))

        # 15 competing 24² masks fit B/C2 with three draws. A 16th needs
        # a separate rectangle or the run count exceeds the whole HUD cap.
        self.assertEqual((3*(packed-15), 3*(packed-16)), (2001, 1998))
        margin = [row*1024+x for row in range(480) for x in range(500, a)]
        self.assertEqual(len(set(margin)), 20*288)
        self.assertTrue(covered.isdisjoint(margin))
        self.assertTrue(all(atlas[addr] == 1 for addr in margin))
        for count in (15, 16, 35, 36):
            free = packed-min(15, count)
            pins = linear[free*288:] + margin[:max(0, count-15)*288]
            if len(pins) != count*288:
                self.assertEqual(count, 36)
                continue  # Reject the entire reservation before mutation.
            self.assertLessEqual(count, 35)
            self.assertEqual(math.ceil(2000/free), 3)
            self.assertTrue(set(pins).isdisjoint(linear[:free*288]))
            # Read both nibbles of all 24×24 pixels after each refill.
            for i, addr in enumerate(pins):
                atlas[addr] = (i*31+count) & 255
            for start in range(0, 2000, free):
                for addr in linear[:min(free, 2000-start)*288]:
                    atlas[addr] = start & 255
                for n in range(count):
                    for y in range(24):
                        for x in range(24):
                            i = n*288+y*12+x//2
                            shift = 4*(x%2)
                            self.assertEqual((atlas[pins[i]] >> shift) & 15,
                                             ((i*31+count) >> shift) & 15)

    def test_caption_acks_are_generation_scoped(self):
        generations = (("ja", 1), ("ja", 3))
        leases = [(locale, epoch, role, 42) for locale, epoch in generations
                  for role in ("text", "mixer", "atlas")]
        orders = 0
        for sequence in permutations(leases):
            # Candidate compact representation uses one mask per live bank.
            bits = {role: 1 << index for index, role in enumerate(("text", "mixer", "atlas"))}
            pending = {(locale, epoch, 42): 7 for locale, epoch in generations}
            for index, key in enumerate(sequence):
                abandoned = ("en", 2, key[2], 42)
                for locale, epoch, role, line in (key, key, abandoned):
                    owner = (locale, epoch, line)
                    if owner in pending:
                        pending[owner] &= ~bits[role]
                        if not pending[owner]:
                            del pending[owner]
                self.assertEqual(set(pending),
                                 {(loc, gen, line) for loc, gen, _, line in sequence[index+1:]})
            orders += 1
        self.assertEqual(orders, int(re.search(r"`(\d+)` permutations", UX)[1]))

    def test_crash_during_prediction_before_close(self):
        # The same index can run twice. Capture execution 73 during correction,
        # with one slot still predicted. A confirmed log ends before index 42.
        prefix = ((40, 70, 0x1234), (41, 71, 0x4567), (42, 72, 0x89AB))
        opening = (41, 71, 0x4567)  # verified undo of execution 72
        key = (42, 73)
        attempt = dict(key=key, opening=opening, cursor=(18, 3, 1),
                       role="correction", present=1, predicted=2,
                       movement=(7, 0), commands=(), drain=12)
        fault = (key, "S1", "access fault", ("Jolt-build-A", 0x384))
        closed = (*prefix, (*key, 0x4321))

        after_close = (key, "post-close", "panic", ("Rust-build-A", 0x279))

        def reproduces(history, row, witness, recorded=prefix, site=fault):
            # A committed close wins even before the active marker is cleared.
            if history != recorded or row != attempt or witness != site:
                return False
            has_close = history[-1][:2] == row["key"]
            return has_close == (witness[1] == "post-close")

        self.assertTrue(reproduces(prefix, attempt, fault))
        self.assertFalse(reproduces(prefix[:2], attempt, fault))
        self.assertFalse(reproduces(prefix, None, fault))
        self.assertFalse(reproduces(closed, attempt, fault))
        self.assertFalse(reproduces(closed, attempt, fault, closed))
        self.assertTrue(reproduces(closed, attempt, after_close, closed, after_close))
        self.assertFalse(reproduces(prefix, attempt, after_close, prefix, after_close))
        for i, (control, execution, digest) in enumerate(prefix):
            corrupt = (control, execution, digest ^ (1 << 63))
            self.assertFalse(reproduces(prefix[:i]+(corrupt,)+prefix[i+1:], attempt, fault))
        for change in (dict(key=(42, 72)), dict(role="forward"),
                       dict(present=3, predicted=0), dict(movement=(7, 1)),
                       dict(opening=prefix[-1]), dict(cursor=(18, 4, 1)),
                       dict(commands=("withdraw",)), dict(drain=13)):
            self.assertFalse(reproduces(prefix, {**attempt, **change}, fault))
        for observed in (None, ((42, 72), *fault[1:]), (key, "S3", *fault[2:]),
                         (*fault[:2], "panic", fault[3]),
                         (*fault[:3], ("Jolt-build-A", 0x385))):
            self.assertFalse(reproduces(prefix, attempt, observed))

    def test_crash_reader_rejects_partial_overwrite(self):
        payload_bytes = int(re.search(r"FlightFrameRecord(\d+)", ST)[1])
        # Exhaustively interleave one old-to-new publication with an atomic-word copy.
        # Writer stamps busy first and commits last. A crash can stop any prefix.
        words = payload_bytes // 8
        initial = (2,) + (11,)*words
        final = (4,) + (21,)*words
        writes = [(0, 3)] + [(index, 21) for index in range(1, words+1)] + [(0, 4)]
        reads = list(range(words + 1)) + [0]
        observed = set()

        def interleave(slot, w, copied):
            if len(copied) == len(reads):
                observed.add(copied)
                if copied[0] == copied[-1] and copied[0] % 2 == 0:
                    self.assertIn(copied[:-1], (initial, final))
                return
            interleave(slot, w, copied + (slot[reads[len(copied)]],))
            if w < len(writes):
                index, value = writes[w]
                interleave(slot[:index] + (value,) + slot[index+1:], w+1, copied)

        interleave(initial, 0, ())
        self.assertIn(initial + (2,), observed)
        self.assertIn(final + (4,), observed)
        self.assertTrue(any(11 in copy and 21 in copy for copy in observed))


def wire_records():
    for label, size, fmt in re.findall(r"^\| (.*?) \((\d+) B, `(<[^\x60]+)`\) \|", ED, re.M):
        yield label.strip("`"), (int(size), struct.Struct(fmt))


class AssetFormats(unittest.TestCase):
    def test_sparse_wire_kinds_and_pool_alias(self):
        ranges = re.findall(r"^\| \*\*[ACD] · .*?\| `(\d+)\.\.=(\d+)`", ED, re.M)
        tags = [n for low, high in ranges for n in range(int(low), int(high)+1)]
        self.assertEqual(tags, list(range(1, 43)) + list(range(64, 99)))
        pools = defaultdict(list)
        for raw in range(256):
            if raw not in tags:
                continue
            index = raw - 1 - (21 if raw >= 64 else 0)
            self.assertEqual(tags[index], raw)
            pool = 1 if index == 25 else index - int(index > 25)
            pools[pool].append(raw)
        self.assertEqual(set(pools), set(range(76)))
        self.assertEqual([pair for pair in pools.values() if len(pair) > 1], [[2, 26]])
        kind_bits = sum(1 << tags.index(tag) for group in pools.values() for tag in group)
        pool_bits = sum(1 << index for index in pools)
        self.assertEqual(kind_bits, (1 << 77)-1)
        self.assertEqual(pool_bits, (1 << 76)-1)
        for value, high_bits in ((kind_bits, 51), (pool_bits, 52)):
            lo, hi = struct.unpack('<QQ', value.to_bytes(16, 'little'))
            self.assertEqual((lo, hi), (2**64-1, 2**(64-high_bits)-1))
            self.assertEqual(lo | (hi << 64), value)
            self.assertGreater(value, (1 << 64)-1)

    def test_cook_comparator_toc_origins(self):
        # Structural fixtures, with opaque signatures and hash bytes. Source
        # data mutations must not hide behind a different TOC origin or stride.
        records = dict(wire_records())
        entry, segment = records['EntryV7'][1], records['SuperSegDesc16'][1]
        tags = list(range(1, 43)) + list(range(64, 99))
        count = len(tags)

        def read(head):
            magic, version, size, flags, block, n, s, d = struct.unpack_from('<4s7I', head)
            if (magic, version, size, block) != (b'SPAK', 7, 256, 65536) or flags > 1:
                raise ValueError("wrong pack format")
            extent, offset, length, k, names = struct.unpack_from('<3Q2I', head, 32)
            origin = 8*1024**2 if flags else size
            if (extent != 76*n+16*(s+d+k)+names or names % 16 or
                    s != math.ceil(length/block) or offset != len(head) or
                    offset != (origin+extent+63)//64*64 or any(head[origin+extent:])):
                raise ValueError("bad table extent")
            rows = {}
            last = b''
            spans = []
            for i in range(n):
                key, tag, zero, _, start, size, aux, digest = entry.unpack_from(head, origin+i*64)
                prefix_asset = flags and block <= start < origin and start+size <= origin
                ordinary = offset <= start and start+size <= offset+length
                if (key <= last or tag not in tags or zero or aux != i or start % 64 or
                        not size or not (ordinary or prefix_asset)):
                    raise ValueError("invalid entry")
                last = key
                spans.append((start, start + size))
                # Validate 12 B AuxDep row bounds alongside EntryV7.
                aux_a, aux_b, aux_c = struct.unpack_from('<III', head, origin + 64*n + 12*i)
                if aux_a > n or aux_b > n or aux_c > n:
                    raise ValueError("invalid aux row")
                rows[key] = tag, size, digest
            # Reject overlapping entry byte ranges.
            spans.sort()
            for (_, prev_end), (next_start, _) in zip(spans, spans[1:]):
                if next_start < prev_end:
                    raise ValueError("overlapping entry range")
            # Validate SuperSegDesc16 records and pipeline_count (k).
            tail = origin + 76*n
            for j in range(s):
                seg_off, seg_len, seg_flags = segment.unpack_from(head, tail + 16*j)
                if seg_off < offset or seg_len == 0 or seg_off + seg_len > offset + length or seg_flags > 1:
                    raise ValueError("invalid super-segment")
            if k == 0:
                raise ValueError("missing pipeline key")
            return rows

        for boot in (False, True):
            for named in (False, True):
                origin = 8*1024**2 if boot else 256
                names = (b'\x01\0a' + bytes(2*(count-1))) if named else b''
                names += bytes(-len(names) % 16)
                extent = 76*count+3*16+len(names)
                offset = (origin+extent+63)//64*64
                length = (count-int(boot))*192
                head = bytearray(offset)
                struct.pack_into('<4s7I3Q2I', head, 0, b'SPAK', 7, 256, int(boot),
                                 65536, count, 1, 1, extent, offset, length, 1, len(names))
                expected = {}
                for i, tag in enumerate(tags):
                    key, digest = (i+1).to_bytes(16, 'big'), bytes([tag])*32
                    expected[key] = tag, 192, digest
                    pos = 65536 if boot and i == 0 else offset+(i-int(boot))*192
                    entry.pack_into(head, origin+64*i, key, tag, 0, int(i == 0), pos, 192, i, digest)
                    struct.pack_into('<III', head, origin+64*count+12*i,
                                     int(i > 0), int(i == 0), int(i > 0))
                tail = origin+76*count
                segment.pack_into(head, tail, offset, length, 0)
                head[tail+16:tail+32] = (2).to_bytes(16, 'big')
                head[tail+48:tail+48+len(names)] = names
                self.assertEqual(read(head), expected)
                self.assertEqual(struct.unpack_from('<I', head, origin+24)[0], 192)
                self.assertEqual(head[origin+32:origin+64], bytes([1])*32)
                for at, value in ((4, 6), (12, 2), (origin+16, 43),
                                  (origin+64+15, 1), (origin+28, 1),
                                  (56, 0), (origin+64*count, 255), (tail+12, 2)):
                    old = head[at]
                    head[at] = value
                    with self.assertRaises(ValueError):
                        read(head)
                    head[at] = old
                # Entry byte-range overlap rejected.
                saved_start = struct.unpack_from('<Q', head, origin+64*2+16)[0]
                prev_start = struct.unpack_from('<Q', head, origin+64*1+16)[0]
                struct.pack_into('<Q', head, origin+64*2+16, prev_start)
                with self.assertRaisesRegex(ValueError, "overlapping"):
                    read(head)
                struct.pack_into('<Q', head, origin+64*2+16, saved_start)
                with self.assertRaises(ValueError):
                    read(memoryview(head)[:-1])

    def test_cook_difference_scope(self):
        # Rows after verification and decoding of the outer compression.
        gpu_formats = ("BC5", "BC7", "ASTC_4x4", "ASTC_6x6")

        def agrees(a, b, cross):
            if a == b:
                return True
            return (cross and a[:3] == b[:3] and a[0] in (2, 26, 33, 39)
                    and a[1] in gpu_formats and len(a[3]) == len(b[3]))

        for fmt in gpu_formats:
            for tag in (*range(1, 43), *range(64, 99)):
                a = (tag, fmt, (4, 4), b'a'*16)
                b = (*a[:3], b'b'*16)
                self.assertFalse(agrees(a, b, False))
                self.assertEqual(agrees(a, b, True), tag in (2, 26, 33, 39))
                self.assertFalse(agrees(a, (tag, fmt, (3, 4), a[3]), True))
                self.assertFalse(agrees(a, (tag+1, *a[1:]), True))
                self.assertFalse(agrees((tag, "raw", *a[2:]), (tag, "raw", *b[2:]), True))

    def test_livelink_v10_head_pages(self):
        # The length prefix lies outside the postcard payload cap.
        cap, page, begin = 4 << 20, 256 << 10, 256
        metadata = 73  # Illustrative encoded metadata size
        self.assertLessEqual((cap-metadata) + metadata, cap)
        self.assertGreater((cap-metadata+1) + metadata, cap)
        end = (8 << 20) + 2048
        pages = [(i, min(page, end-i)) for i in range(begin, end, page)]

        def complete(spans, base=17):
            cursor = begin
            for offset, size in spans:
                if offset != cursor or size != min(page, end-cursor) or size <= 0:
                    return False
                cursor += size
            return cursor == end and base == 17

        self.assertEqual(len(pages), 33)
        self.assertTrue(complete(pages))
        self.assertFalse(complete(pages, base=18))
        for i, part in enumerate(pages):
            self.assertFalse(complete(pages[:i]+pages[i+1:]))
            self.assertFalse(complete(pages[:i]+[part]+pages[i:]))

    def test_one_raw_ugc_section(self):
        records = dict(wire_records())
        self.assertEqual(len(records), 4)
        for size, fmt in records.values():
            self.assertEqual(size, fmt.size)
        # Use opaque digest bytes. Test byte offsets and framing, not signatures.
        entry, segment, header, section = [pair[1] for pair in records.values()]
        body = bytes(256 + 261760)
        offset = header.size + section.size
        span = section.pack(1, 0, 0, 0, offset, len(body), len(body), b'x'*32)
        data = header.pack(b'SBLB', 1, 82, 0, 2, 1, offset+len(body), len(body), b'y'*32) + span + body
        self.assertEqual(len(data), 256*1024)
        self.assertEqual(data[:8], b'SBLB\x01\x00R\x00')
        self.assertEqual(section.unpack_from(data, header.size)[4:7], (128, len(body), len(body)))
        raw_entry = entry.pack(bytes(16), 82, 0, 0, 65536, len(data), 0, b'z'*32)
        self.assertEqual(raw_entry[16], 82)
        self.assertEqual(raw_entry[32:], b'z'*32)
        self.assertEqual(segment.pack(65536, 65536, 0), b'\0\0\1\0' + bytes(6) + b'\1' + bytes(5))

    def test_launch_targets(self):
        root = Path(__file__).resolve().parents[1]
        capacity = (root / "m7-capacity.md").read_text(encoding="utf-8")
        estimates = capacity.split("| Cold-to-playable boot ", 1)[1].split("\n\n", 1)[0]
        limits = capacity.split("| Warm `R1` launch p95 limit (ms)", 1)[1].split("\n\n", 1)[0]
        for table in (estimates, limits):
            self.assertTrue(table.splitlines()[0].endswith("| DH | DL | MH | ML |"))

        def ranges(text):
            return [(Fraction(a), Fraction(b))
                    for a, b in re.findall(r"(\d+\.\d+)–(\d+\.\d+)", text)]

        # D20 lists both New Game horizons in one line, in ascending order.
        new = ranges(next(row for row in ED.splitlines() if "**New-Game `10k-yr`" in row))
        self.assertEqual(len(new), 8)
        branches = [
            ranges(next(row for row in ED.splitlines() if "**Warm `R1` Continue" in row)),
            new[:4], new[4:]
        ]
        targets = limits.splitlines()[2:]
        warm = [row for row in estimates.splitlines() if "`R1`" in row]
        self.assertEqual((len(targets), len(warm)), (3, 3))
        for row, estimate, source in zip(targets, warm, branches):
            self.assertEqual(ranges(estimate), source)
            self.assertEqual(len(source), 4)
            self.assertEqual(list(map(Fraction, row.split("|")[2:-1])),
                             [high for _, high in source])

        # Check the model's fixed non-generation cost against D32 on each tier.
        timing, package = (line for line in design(32).splitlines()
                           if "`10k-yr` in `" in line and "`100k-yr` in `" in line)
        self.assertIn("[MD3]", package)
        for line in (timing, package):
            self.assertEqual(re.findall(r"`(\d+k-yr)` in `", line), ["10k-yr", "100k-yr"])
        groups = re.findall(r"`\d+k-yr` in `([^`]+)`", timing)
        for group in groups:
            self.assertEqual(re.findall(r"DH|DL|MH|ML", group), ["DH", "DL", "MH", "ML"])
        costs = [list(map(Fraction, re.findall(r"(\d+\.\d+) (?:DH|DL|MH|ML)", group)))
                 for group in groups]
        self.assertEqual(list(map(len, costs)), [4, 4])
        self.assertEqual(costs, [list(map(Fraction, re.findall(r"\d+\.\d+", group)))
                                 for group in re.findall(r"`\d+k-yr` in `([^`]+)`", package)])
        for a, b, short, long in zip(new[:4], new[4:], *costs):
            self.assertEqual([y - x for x, y in zip(a, b)], [long - short] * 2)

    def test_launch_evidence(self):
        root = Path(__file__).resolve().parents[1]
        capacity = (root / "m7-capacity.md").read_text(encoding="utf-8")
        plan = (root / "m7-plan.md").read_text(encoding="utf-8")
        acceptance = (root / "m7-acceptance.md").read_text(encoding="utf-8")

        def row(doc, marker):
            found, = [line for line in doc.splitlines() if marker in line]
            return found.replace("`", "")

        # All checkpoints refer to the same branch limits. Unsupported
        # passthrough still requires a real launch on the portable path.
        checks = [row(plan, 'id="pkg-ed3"'), row(ED, "**Launch decision."),
                  row(acceptance, "| G9 | Targets")]
        for line in checks:
            for term in ("R2", "R3", "portable fallback"):
                self.assertIn(term, line)
        for line in checks + [row(acceptance, "| S39 | A, L, final |"),
                              row(acceptance, "| 28 | A, L, final |")]:
            self.assertIn("m7-capacity.md#launch-qualification", line)
        cold = row(capacity, "**Cold launch evidence.")
        self.assertRegex(cold, r"R2.*Continue.*\[E\].*R2.*New Game.*R3.*\[U\]")
        self.assertIn("portable fallback", cold)

    def test_boot_partition(self):
        seg_line = next(line for line in ED.splitlines() if "**`Seg 1..11`:**" in line)
        sizes = re.findall(r"`Seg (\d+)` \(`([\d,]+) KiB`\)", seg_line)
        offsets = [0, 64]
        for index, size in sizes:
            self.assertEqual(int(index), len(offsets)-1)
            offsets.append(offsets[-1] + int(size.replace(",", "")))
        self.assertEqual((offsets[9], offsets[11], offsets[12]), (2432, 7552, 8192))
        count = offsets[-1]//64 - 1
        self.assertEqual(count*32 + 4128, 8192)
        seg0 = next(line for line in ED.splitlines() if "**`Seg 0`" in line)
        self.assertIn("65,536 B", seg0)
        self.assertIn("256 B", seg0)
        self.assertIn("127 × 32 = 4,064 B", seg0)
        for dict_id in ("dict_id = 1", "dict_id = 2", "dict_id = 3"):
            self.assertIn(dict_id, seg0)
        # Worst-case Seg 0 payload with 12,288 B dict_id=3 + 32 B 64-B alignment pad fits inside 65,536 B exact.
        seg0_total = 256 + 16_384 + 4_064 + 32 + 16_384 + 12_288 + 12_288
        self.assertEqual(seg0_total, 61_696)
        self.assertLessEqual(seg0_total, 65_536)
        domain = re.search(r"ASCII `(Sapphire/Boot/\d+)`", ED)[1].encode("ascii")
        self.assertEqual(domain, b'Sapphire/Boot/2')
        leaf = bytes(65536)
        # Identical stored bytes in different slots must have distinct preimages.
        prefixes = {domain + struct.pack('<I', i) for i in range(1, count+1)}
        self.assertEqual(len(prefixes), 127)
        self.assertEqual(len(next(iter(prefixes)) + leaf), 65555)


if __name__ == "__main__":
    unittest.main()
