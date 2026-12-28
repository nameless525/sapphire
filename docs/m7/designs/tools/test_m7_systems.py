"""Offline scalar and layout checks for D26–D29. These do not measure runtime."""
from fractions import Fraction
import itertools
from pathlib import Path
import re
import struct
import sys
import unittest

if __package__:
    from .experiments import fields
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import fields


def design(number):
    directory = Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
    return next(directory.glob(f"m7-d{number}-*.md")).read_text(encoding="utf-8").replace("`", "")


def numbers(pattern, source):
    """Read the published dimensions, allowing Markdown and thousands separators."""
    match = re.search(pattern, source)
    if not match:
        raise AssertionError(f"Missing design dimensions for {pattern}")
    return tuple(int(value.replace(",", "")) for value in match.groups())


def close_hole(table, hole):
    """Shift within a circular cluster, stopping at the first vacant bucket."""
    n = len(table)
    start = hole
    table[hole] = None
    for offset in range(1, n):
        index = (start + offset) % n
        key = table[index]
        if key is None:
            return
        if (hole - key) % n < (index - key) % n:
            table[hole], table[index] = key, None
            hole = index
    raise AssertionError("No terminal vacancy")


class WorldSystems(unittest.TestCase):
    def test_regional_xor_returns_to_immutable_extent(self):
        size, zeros = numbers(r"a (\d+)-byte Day-1 tree.*?yields (\d+) zero XOR bytes", design(27))
        identity = (2, 89, "objects", 1)  # realm, region, stream owner, schema
        original = bytes(range(256)) * 2
        self.assertEqual(len(original), size)
        day_one = {identity: original}

        def encode(target, stream=identity):
            if target is None:
                return "deleted", None
            base = day_one.get(stream)
            if base is None or len(base) != len(target):
                return "zero", target
            return "day-one", bytes(a ^ b for a, b in zip(base, target))

        changed = original[:-1] + bytes([original[-1] ^ 0x80])
        enlarged = original + b"!"
        expected = bytes(zeros) + b"\x80"
        self.assertEqual(encode(enlarged), ("zero", enlarged))
        self.assertEqual(encode(b""), ("zero", b""))
        self.assertEqual(encode(None), ("deleted", None))
        for intermediate in ((), (enlarged,), (enlarged, b"", None)):
            # Peers at the same revision with different local save histories.
            snapshots = [encode(data) for data in (*intermediate, changed)]
            self.assertEqual(snapshots[-1], ("day-one", expected))
            self.assertEqual(encode(snapshots[-1][1])[1], changed)
        for field, other in enumerate((3, 90, "fields", 2)):
            stream = identity[:field] + (other,) + identity[field + 1:]
            self.assertEqual(encode(changed, stream), ("zero", changed))

    def test_field_horizontal_layers_and_paused_face(self):
        # Packet y is horizontal Z and packet z is vertical Y.
        def address(x, y, z):
            return fields._index(x, z, y)

        for y in range(4):
            surface = sum(1 << address(x, y, z) for x, z in itertools.product(range(4), repeat=2))
            self.assertEqual(surface, fields.LAYERS[y])
        wall = sum(1 << address(0, y, z) for y, z in itertools.product(range(4), repeat=2))
        self.assertEqual([bin(wall & layer).count("1") for layer in fields.LAYERS], [4]*4)

        # A cell on a brick face sits between two independent time holds.
        source = address(3, 1, 2)
        receiver = address(4, 1, 2)
        neighbors = fields._neighbors()

        def sweep(old, paused):
            new = old.copy()
            for i, adjacent in enumerate(neighbors):
                if i not in paused:
                    change = sum(old[j] - old[i] for j in adjacent if j not in paused)
                    new[i] += (4096*change + 16384) // 32768
            return new

        state = [0] * 512
        state[source] = 4
        # Clearing either of two holds first must not wake or advance this cell.
        for order in ((1, 2), (2, 1)):
            holds = set(order)
            due = [0] * 8
            for volume in order:
                holds.remove(volume)
                if not holds:
                    fields._spread(due, source // 64, 1 << (source % 64))
                else:
                    self.assertEqual(sweep(state, {source}), state)
                    self.assertEqual(sum(due), 0)
            # Thaw wakes both sides, even with unchanged material and gauge.
            self.assertTrue(due[receiver // 64] & (1 << (receiver % 64)))
        unfrozen = sweep(state, set())
        self.assertEqual((unfrozen[source], unfrozen[receiver], sum(unfrozen)), (1, 1, 7))
        held = sweep(state, {receiver})
        self.assertEqual((held[source], held[receiver]), (2, 0))

    def test_advection_including_negative_flow_extreme(self):
        # D26 clamps macro flow symmetrically to [-127, +127] at ingress (-128 -> -127).
        # On biased endpoints, sum <= 32,704 fits u16, and mulhi(sum, 512) performs /128.
        doc = design(26)
        self.assertIn("[-127, +127]", doc)
        self.assertIn("-128 -> -127", doc)
        bias, shift = numbers(r"mix = .*?\+ (\d+)\) >> (\d+)", doc)
        multiplier, = numbers(r"mulhi\(sum,(\d+)\)", doc)
        self.assertEqual((bias, shift), (64, 7))
        clamp_flow = lambda f: max(-127, min(127, f))
        self.assertEqual(clamp_flow(-128), -127)
        self.assertEqual(abs(clamp_flow(-128)), abs(clamp_flow(127)))
        for a in (0, 1, 127, 128, 254, 255):
            for b in range(256):
                for flow in range(-128, 128):
                    t = abs(clamp_flow(flow))
                    value = a * (128 - t) + b * t + bias
                    if not 0 <= value <= 32704:
                        self.fail("u16 advection overflow")
                    expected = a + ((b - a) * t + 64) // 128
                    actual = (a + b + 1) >> 1 if t == 64 else value * multiplier >> 16
                    if actual != expected:
                        self.fail((a, b, t, expected, actual))

    def test_market_ema_sign_and_extreme_spread(self):
        doc = design(27)
        sign = int(re.search(r"SIGN_47 = (0x[\dA-Fa-f_]+)", doc).group(1), 16)
        mask = (1 << 64) - 1
        prices = (-(1 << 31), -65537, -1, 0, 1, 65537, (1 << 31) - 1)
        for p, q, w in itertools.product(prices, prices, (0, 1, 16384, 32768, 65535, 65536)):
            bits = (q * w - p * w) & mask
            shifted = (((bits >> 16) ^ sign) - sign) & mask
            signed = shifted if shifted < 1 << 63 else shifted - (1 << 64)
            self.assertEqual(p + signed, ((65536 - w) * p + w * q) // 65536)
        bread, silk = numbers(r"Bread (\d+) and Silk (\d+)", doc)
        change = [(price - 65536) / 65536 * 100 for price in (bread, silk)]
        self.assertEqual([round(x, 1) for x in change], [167.8, 28.9])
        self.assertEqual(round(change[0] / change[1], 1), 5.8)

    def test_private_provenance_cannot_replace_full_witness(self):
        doc = design(27)
        payload, presence = numbers(r"low (\d+) bits plus bit (\d+) set for presence", doc)
        generation, slot = numbers(r"(\d+)-bit gen \+ (\d+)-bit slot", design(26))
        self.assertEqual((generation, slot, generation + slot), (35, 13, 48))
        mask = (1 << payload) - 1
        node = struct.Struct("<IIQ")
        self.assertEqual(node.size, numbers(r"witness:u64 \((\d+) B", doc)[0])
        self.assertEqual(struct.calcsize("<IIQHHI"), numbers(r"separate (\d+)-byte projection", doc)[0])
        # Packed 12 B hot ring binding = 6 B u48 ObjectId + 6 B u48 FactId.
        self.assertIn("u48 ObjectId [6 B] + full 48-bit FactId [6 B]", doc)

        def private_link(fact_id):
            if not (1 << slot) <= fact_id < 1 << (slot + generation):
                raise ValueError("invalid fact generation")
            return (1 << presence) | (fact_id & mask)

        first = 65536 << slot
        later = 131072 << slot
        self.assertEqual(private_link(first), 0x20000000)
        self.assertEqual(private_link(first), private_link(later))
        # Identical low bits, distinct durable 48-bit identities, including max 35-bit gen.
        for fact in (first, later, (1 << 48) - 1):
            hot = struct.pack("<III", 3, 4, private_link(fact))
            saved = node.pack(3, 4, fact)
            self.assertEqual(len(saved) - len(hot), 4)
            self.assertEqual(node.unpack(saved), (3, 4, fact))
            self.assertEqual(private_link(fact) >> 30, 0)
        for invalid in (0, (1 << slot) - 1, 1 << 48, (1 << 64) - 1):
            with self.assertRaises(ValueError):
                private_link(invalid)

    def test_tag_map_packing_and_wrapped_deletion(self):
        doc = design(27)
        sizes = numbers(r"With ([\d,]+)/([\d,]+) buckets", doc)
        widths = numbers(r"packed (\d+)/(\d+)-bit slot", doc)
        payload = numbers(r"indices cost ([\d,]+)/([\d,]+) B", doc)
        metadata = numbers(r"leaves (\d+)/(\d+) B of map metadata", doc)
        for n, width, packed, header, budget in zip(sizes, widths, payload, metadata, (23040, 100352)):
            self.assertEqual(n * (8 + width), packed * 8)
            self.assertEqual(packed + header, budget)
            self.assertEqual(round(100 * (1 << width) / n, 2), 94.12)
            # Mixed home buckets, colliding tags and a cluster spanning zero.
            keys = [n * (i + 1) + h for i, h in enumerate((n-2, n-2, 0, n-1, 1, n-2, 1))]
            table = [None] * n
            for key in keys:
                index = key % n
                while table[index] is not None:
                    index = (index + 1) % n
                table[index] = key
            for deleted in keys:
                repaired = table.copy()
                close_hole(repaired, repaired.index(deleted))
                self.assertEqual({key for key in repaired if key is not None}, set(keys) - {deleted})
                for key in set(keys) - {deleted}:
                    index = key % n
                    while repaired[index] != key:
                        self.assertIsNotNone(repaired[index], (deleted, key))
                        index = (index + 1) % n

    def test_identity_horizon_and_last_reserved_id(self):
        doc = design(27)
        maximum, = numbers(r"last \+ outstanding \+ new <= ([\d,]+)", doc)
        self.assertEqual(maximum, (1 << 48) - 1)
        years, days, rate, fast = numbers(
            r"a (\d+) × (\d+) day run at (\d+) new IDs/second \(([\d,]+) IDs", doc)
        run = years * days * 86400
        self.assertEqual(rate * run, fast)
        self.assertGreater(fast, (1 << 32) - 1)  # Overflowed legacy u32.
        self.assertLess(fast, maximum)           # < 0.002% of canonical u48.
        self.assertEqual(round(100 * fast / maximum, 4), 0.0018)
        # Budgeted ObjectIdHi16 (16/64 KiB) + Section 7 packed 4 + 6N B u48 refs.
        self.assertEqual((8192 * 2, 32768 * 2), (16 * 1024, 64 * 1024))
        self.assertIn("4 + 6N B", doc)
        self.assertIn(f"{4 + 6 * 8192:,} / {4 + 6 * 32768:,} B", doc)
        # A pending grant must survive a save in checked u64 and cannot be spent by a split.
        last, pending = struct.unpack("<QQ", struct.pack("<QQ", maximum - 3, 2))
        self.assertGreater(last + pending + 2, maximum)
        self.assertEqual(last + pending + 1, maximum)
        last += 1
        last, pending = last + pending, 0
        self.assertGreater(last + pending + 1, maximum)

    def test_rigid_body_and_compound_leases(self):
        doc = design(27)
        d8 = next((Path(__file__).resolve().parents[1] / "subsystems").glob("*/m7-d8-*.md"))
        shared = next(line for line in d8.read_text(encoding="utf-8").splitlines()
                      if line.startswith("| Mutable slots / dynamic throwables"))
        # D8 publishes DH through ML. D27 states the admission limits in reverse order.
        limits = [tuple(map(int, column.split("/")[:2])) for column in shared.split("|")[2:-1]]
        bodies = numbers(r"active rigid component \((\d+)/(\d+)/(\d+)/(\d+) ML", doc)
        compounds = numbers(r"compound shared with M9 \((\d+)/(\d+)/(\d+)/(\d+)\)", doc)
        self.assertEqual(list(zip(compounds, bodies)), limits[::-1])
        self.assertEqual(min(8, bodies[0], compounds[0] - 3), 1)
        self.assertLess(bodies[0], 16)

    def test_decay_phase_across_clock_transfers(self):
        denominator, = numbers(r"elapsed_numerator\*q8, (\d+)\*P", design(27))
        quantum = 19
        segments = [(73, 128), (1234567, 0), (43, 49), (4, 256), (359, 510)]
        exact = sum(Fraction(elapsed * rate, 256 * quantum) for elapsed, rate in segments)
        for stride in (13, 97, 2000000):
            steps = carry = 0
            for elapsed, rate in segments:
                for start in range(0, elapsed, stride):
                    delta = min(stride, elapsed - start)
                    due, carry = divmod(carry + delta * rate, denominator * quantum)
                    steps += due
            self.assertEqual(steps, int(exact))
            self.assertEqual(Fraction(carry, denominator * quantum), exact - int(exact))

    def test_expiry_precedes_sale_at_the_same_fractional_instant(self):
        doc = design(27)
        scale, = numbers(r"T = (\d+)\*P", doc)
        limit, = numbers(r"R = realm_rate\*q8 per U, at most ([\d,]+)", doc)
        world, q8 = numbers(r"world rate ([\d,]+), q8 = (\d+)", doc)
        d = 60 * 2**32
        self.assertEqual(limit, 365 * world * 512)
        self.assertTrue(2**64 < (limit - 1) * limit < 2**128)
        expiry = divmod(scale * d, world * q8)
        sale = divmod(256 * d, world * 7)
        self.assertEqual(expiry[0], sale[0])
        self.assertEqual(expiry[1] * world * 7, sale[1] * world * q8)
        whole, num, den = numbers(r"offset ([\d,]+) \+ (\d+)/(\d+) U", doc)
        deadline = expiry[0] + Fraction(expiry[1], world * q8)
        self.assertEqual(deadline, whole + Fraction(num, den))
        self.assertEqual(deadline * world / d, Fraction(256, 7))
        # Rounding the local deadline first admits a sale that should lose the tie.
        rounded = Fraction((scale * d + q8 - 1) // q8, world)
        self.assertGreater(rounded, deadline)
        self.assertEqual(rounded // 1, deadline // 1)

    def test_fractional_transfer_freeze_and_restore(self):
        d = 60 * 2**32
        world = 65536
        threshold = 256 * d
        seventh = Fraction(d, world * 7)

        def advance(carry, elapsed, rate):
            n, h = carry.numerator, carry.denominator
            x, y = elapsed.numerator, elapsed.denominator
            count, remainder = divmod(n * y + x * rate * h, threshold * h * y)
            return count, Fraction(remainder, h * y)

        def next_due(carry, rate):
            n, h = carry.numerator, carry.denominator
            gap = threshold * h - n
            if gap <= 0:
                return 0
            if not rate:
                return None
            q, a = divmod(gap, rate * h)
            return q + Fraction(a, rate * h)

        count, phase = advance(Fraction(0), seventh, world)
        self.assertEqual((count, phase), (0, Fraction(d, 7)))
        self.assertEqual(phase.denominator, 7)
        raw = b"".join(v.to_bytes(16, "little") for v in (phase.numerator, phase.denominator))
        restored = Fraction(int.from_bytes(raw[:16], "little"), int.from_bytes(raw[16:], "little"))
        self.assertIsNone(next_due(restored, 0))
        self.assertEqual(next_due(Fraction(threshold), 0), 0)
        self.assertEqual(advance(restored, seventh, 0), (0, phase))
        remaining = next_due(restored, world)
        self.assertEqual((2 * seventh + remaining) * world / d, 256 + Fraction(1, 7))
        self.assertEqual(advance(restored, remaining, world), (1, 0))
        # A transfer partway through a funded U must split the prefix and suffix.
        suffix = 1 - seventh % 1
        _, resumed = advance(phase, suffix, 3 * world)
        self.assertEqual(resumed, (seventh + 3 * suffix) * world)
        self.assertNotEqual(resumed, (seventh + suffix) * world)

    def test_portal_atlas_depth_pages(self):
        doc = design(28)
        width, height = numbers(r"On ML it is AN4a M0, (\d+)×(\d+)", doc)
        bits, payload, pages, reserved = numbers(
            r"D(\d+)Float atlas costs ([\d,]+) B of ML payload, (\d+) planning pages \(([\d,]+) B\)", doc)
        self.assertEqual(bits, 32)
        self.assertEqual(width * height * bits, payload * 8)
        page = 16 * 1024
        self.assertEqual(pages, (payload + page - 1) // page)
        self.assertEqual(reserved, pages * page)

    def test_parked_portal_substep(self):
        doc = design(28)
        stride, = numbers(r"(\d+) B per simultaneously admitted continuation", doc)
        mc, da, small, large = numbers(
            r"all ([\d,]+)/([\d,]+) active rows at once requires ([\d,]+)/([\d,]+) B", doc)
        self.assertEqual((mc * stride, da * stride), (small, large))
        # Unit displacement. Two apertures at 1/4 and 3/2 translate by 1 and 2.
        # The second crossing is parked at contact, before its transform.
        def park(ttl, phase):
            grants, residue = divmod(phase + 512, 256)
            first = Fraction(1, 4)
            second = Fraction(3, 2)
            remaining = 1 - first - (second - (first + 1))
            return dict(ttl=ttl, owed=min(ttl, grants) - 1, phase=residue,
                        position=second, left=remaining, force_starts=1)

        def service(state, scale, closed=False):
            if not scale:
                return
            if not closed:
                state["position"] += 2 + state["left"]
            state["ttl"] -= 1
            state["left"] = 0
            if closed or not state["ttl"]:
                state.update(ttl=0, owed=0, phase=0)
                return
            if state["owed"]:
                state["force_starts"] += 1
                state["position"] += 1
                state["ttl"] -= 1
                state["owed"] = 0
                if not state["ttl"]:
                    state["phase"] = 0

        for ttl in (1, 2, 3):
            checkpoint = park(ttl, 173)
            self.assertEqual(checkpoint["left"], Fraction(1, 2))
            restored = checkpoint.copy()
            service(restored, 0)
            self.assertEqual(restored, checkpoint)
            service(restored, 511)
            updates = min(ttl, 2)
            self.assertEqual(restored["position"], 1 + 2 + updates)
            self.assertEqual(restored["force_starts"], updates)
            self.assertEqual(restored["ttl"], ttl - updates)
            self.assertEqual(restored["phase"], 173 if ttl > 2 else 0)
            obstructed = checkpoint.copy()
            service(obstructed, 512, closed=True)
            self.assertEqual(obstructed["position"], Fraction(3, 2))
            self.assertEqual(obstructed["force_starts"], 1)
            self.assertEqual((obstructed["ttl"], obstructed["owed"], obstructed["phase"]), (0, 0, 0))

    def test_brick_payload_and_18_bit_references(self):
        doc = design(28)
        self.assertEqual(struct.calcsize("<Hhii6HH3B8B8B18sx"), 64)
        for profile, count in (("MC", 346), ("DA", 8192), ("UltraCarve", 16384)):
            row = next(line for line in doc.splitlines() if line.startswith(f"| {profile} |"))
            fields = [int(col.replace(",", "")) for col in row.split("|")[2:-1]]
            ctrl = 2736 if profile == "MC" else count * 8
            reserve = 4096 if profile == "MC" else 0
            self.assertEqual(fields[:5], [count * 128, 3 * count * 24, ((count + 3) // 4) * 256,
                                          ctrl, reserve])
            self.assertEqual(sum(fields[:5]), fields[-1])
            if profile == "MC":
                # BS2 ends cleanly at 94,208 B (end of CoW stripe 183), isolating FD1 in stripe 184.
                self.assertEqual(sum(fields[:4]), 94208)
                self.assertEqual(94208 % 512, 0)
            indices = (0, 1, 3*count-1, 0x3FFFE, 0x3FFFF, 3*count, 196607, 196608)
            encoded = sum(value << (18*i) for i, value in enumerate(indices)).to_bytes(18, "little")
            decoded = [(int.from_bytes(encoded, "little") >> (18*i)) & 0x3FFFF for i in range(8)]
            self.assertEqual(tuple(decoded), indices)
            valid = [i < 3*count or i in (0x3FFFE, 0x3FFFF) for i in decoded]
            self.assertEqual(valid, [True]*5 + [False]*3)

    def test_shared_edge_orientation_and_lattice(self):
        doc = design(28)
        codes = numbers(r"reference " + ",".join([r"(\d+)"] * 8), doc)
        self.assertEqual(len(set(codes)), 8)
        self.assertEqual(sorted(codes), list(codes))
        offsets = [4096*a//(a+b) for a, b in itertools.product(codes, repeat=2)]
        self.assertEqual(len(struct.pack("<64H", *offsets)), 128)
        # Mirroring an already rounded reverse crossing can open a 1-unit seam.
        self.assertTrue(any(offsets[8*i+j] + offsets[8*j+i] == 4095
                            for i, j in itertools.product(range(8), repeat=2)))
        pitches = numbers(r"pitch (\d+) for authority, (\d+)/(\d+)", doc)
        for pitch, meters in zip(pitches, (0.5, 2, 8)):
            self.assertEqual(pitch, 4096 * meters)
            # Signed origins must be applied after local quantization.
            origin = -7 * pitch
            for t in offsets:
                vertex = origin + t * pitch // 4096
                self.assertLessEqual(vertex * 4096, origin * 4096 + t * pitch)
                self.assertGreater((vertex + 1) * 4096, origin * 4096 + t * pitch)

    def test_magnitude_only_edit_refreshes_neighbor_chunk_and_split_draw(self):
        # A flat sheet with a chunk boundary in Y and a draw split in Z.
        doc = design(28)
        pitch, = numbers(r"pitch (\d+) for authority", doc)
        meters, = numbers(r"(\d+) m Super-Chunk", doc)
        seam = meters * 4096 // pitch
        points = itertools.product((1, 2), range(seam-3, seam+3), range(3, 8))
        before = {p: -25 if p[0] == 1 else 25 for p in points}
        after = before.copy()
        edit = (1, seam-1, 5)
        after[edit] = -1050

        def owner(low):
            x, y, z = low
            return y // seam, z // 5, low

        def quad(volume, low, vertex):
            x, y, z = low
            return {(x, j, k): vertex(volume, (x, j, k))[0] * pitch // 4096
                    for j, k in itertools.product((y-1, y), (z-1, z))}

        def rebuild(volume):
            edges = itertools.product((1,), range(seam-2, seam+2), range(4, 7))
            return {owner(lo): quad(volume, lo, fields._reference_vertex) for lo in edges}

        cached = rebuild(before)
        oracle = rebuild(after)
        across = owner((1, seam, 5))
        self.assertEqual(cached[across][(1, seam-1, 4)], 1024)
        # Revisiting only edited edges leaves stale copies on a neighboring quad.
        cached[owner(edit)] = quad(after, edit, fields._vertex)
        self.assertNotEqual(cached[across], oracle[across])
        # Walk every crossing edge of each moved cell to find all copying draws.
        for cell in cached[owner(edit)]:
            corners = fields._corners(cell)
            for i, j in fields.EDGES:
                low, high = corners[i], corners[j]
                if fields._crossing(after, low, high) is not None:
                    cached[owner(low)] = quad(after, low, fields._vertex)
        self.assertEqual(cached, oracle)
        for z in (4, 5):
            self.assertEqual(cached[across][(1, seam-1, z)], 1268)

    def test_settlement_occupancy_and_last_dirty_bit(self):
        doc = design(29)
        active = numbers(r"([\d,]+)/([\d,]+) active maxima", doc)
        local = numbers(r"provision up to ([\d,]+) rows.*?DA can provision ([\d,]+) rows", doc)
        spill = numbers(r"reserve up to ([\d,]+)/([\d,]+) additional rows", doc)
        control = numbers(r"leaving ([\d,]+) B for page references.*?leaving ([\d,]+) B", doc)
        width = struct.calcsize("<IHH3hH")
        for count, resident, extra, other, budget in zip(active, local, spill, control, (7168, 57344)):
            self.assertEqual(resident + extra, count)
            pages = (count + 511) // 512
            self.assertEqual(resident*width + pages*64 + other, budget)
            page, tail = divmod(count - 1, 512)
            self.assertEqual((page, *divmod(tail, 64)), (pages-1, 7, 63))


if __name__ == "__main__":
    unittest.main()
