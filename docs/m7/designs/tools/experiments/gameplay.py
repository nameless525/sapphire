"""D36/37/42 differential kernels. Logical work on fixtures, never frame timing."""
from bisect import bisect_right
from dataclasses import dataclass, field
from itertools import accumulate, product
from random import Random
from struct import Struct


def _row(name, unit, fixture, baseline, optimized):
    return dict(name=name, unit=unit, fixture=fixture,
                baseline=baseline, optimized=optimized)


# D36. Quantized stationary subset of stage 1b. Inputs are immutable post-1a masks.
_SPHERE = Struct("<hhhH")


def _inside(a, b, radius):
    return sum((x - y) ** 2 for x, y in zip(a, b)) <= radius ** 2


def combat_cases():
    targets = tuple(tuple((i, j, -j, (i+j) % 16) for j in range(16)) for i in range(32))
    probes = [(i, i, -i) for i in range(8)]
    for label, masks in (("same four", [15] * 8),
                         ("disjoint", [15 << (4*i) for i in range(8)])):
        yield label, masks, targets, probes


def _place(zones):
    return b"".join(_SPHERE.pack(*s) for s in zones)


@dataclass(frozen=True)
class Placement:
    """Stationary only. The exact immutable zone owner is the revision token."""
    zones: tuple
    packed: bytes = field(init=False)

    def __post_init__(self):
        if (type(self.zones) is not tuple or len(self.zones) > 64 or
                any(type(s) is not tuple or len(s) != 4 or any(type(v) is not int for v in s)
                    for s in self.zones)):
            raise ValueError("expected immutable quantized zones")
        object.__setattr__(self, "packed", _place(self.zones))


def _batches(masks, targets, probes, placements=()):
    """Compare every tested zone, including misses, with the original pose.

    Optional placements are a dense array of immutable owner and span references.
    Charge their production separately. Historical workloads have no frozen rows.
    """
    if (len(targets) > 256 or len(probes) < len(masks) or len(placements) not in (0, len(targets))
            or any(type(mask) is not int or not 0 <= mask < 1 << len(targets) for mask in masks)):
        raise ValueError("invalid target mask or probe count")
    expected = []
    writes = 0
    for source, mask in enumerate(masks):
        for target, zones in enumerate(targets):
            if mask & (1 << target):
                for index, (x, y, z, radius) in enumerate(zones):
                    writes += _SPHERE.size
                    hit = _inside((x, y, z), probes[source], radius)
                    expected.append((target, index, source, hit))

    actual = []
    billed = 0
    mask_size = 8 if len(targets) <= 64 else 32
    for start in range(0, len(masks), 8):
        group = masks[start:start + 8]
        union = 0
        shared = False
        for mask in group:
            shared |= bool(mask & union)
            union |= mask
        if len(group) > 1:
            billed += (len(group) + 1) * mask_size  # retained masks and final union

        def process(target, sources):
            nonlocal billed
            frozen = placements[target] if placements else None
            if type(frozen) is Placement and frozen.zones is targets[target]:
                row = frozen.packed
            else:
                row = _place(targets[target])
                billed += len(row)
            for source in sources:
                for zone, (x, y, z, r) in enumerate(_SPHERE.iter_unpack(row)):
                    hit = _inside((x, y, z), probes[source], r)
                    actual.append((target, zone, source, hit))

        if shared:
            while union:
                bit = union & -union
                process(bit.bit_length() - 1,
                        [start + i for i, mask in enumerate(group) if mask & bit])
                union ^= bit
        else:
            for i, mask in enumerate(group):
                while mask:
                    process((mask & -mask).bit_length() - 1, [start + i])
                    mask &= mask - 1
    assert sorted(expected) == sorted(actual)
    return writes, billed


_HIT_REC = Struct("<BBH")


def _batches_reg(masks, targets, probes):
    """D36 CB1: Bitmask intersection with one u64 mask per lane at 64 targets or fewer.

    Up to 64 targets, all 8 lane masks and the union are nine u64 registers (0 B mask
    scratch). Above that each mask is 256 bits: 36 u64 words do not fit in registers, so
    each group of lanes is charged 288 B. The hit record holds u8 source and target IDs and
    a u16 zone mask, so it accepts 256 of each and 16 zones for a target. Evaluates
    immutable stationary quantized hurtboxes directly without re-packing 128 B/target into
    scratch, writing only a compact 4 B (source, target, hit_bits) result record per
    (source, target) pair.
    """
    if (len(targets) > 256 or len(masks) > 256 or len(probes) < len(masks)
            or any(len(zones) > 16 for zones in targets)
            or any(type(mask) is not int or not 0 <= mask < 1 << len(targets) for mask in masks)):
        raise ValueError("invalid target mask, zone or probe count")
    expected = []
    writes = 0
    for source, mask in enumerate(masks):
        for target, zones in enumerate(targets):
            if mask & (1 << target):
                for index, (x, y, z, radius) in enumerate(zones):
                    writes += _SPHERE.size
                    hit = _inside((x, y, z), probes[source], radius)
                    expected.append((target, index, source, hit))

    actual = []
    scratch_bytes = 0
    for start in range(0, len(masks), 8):
        group = masks[start:start + 8]
        # Eight lane masks and the union: registers up to 64 targets, else 9 x 32 B of words.
        if len(targets) > 64:
            scratch_bytes += 9 * 32
        union = 0
        for mask in group:
            union |= mask
        while union:
            bit = union & -union
            target = bit.bit_length() - 1
            union ^= bit
            zones = targets[target]
            # Evaluate all incident lanes against immutable stationary zones in registers.
            for i, mask in enumerate(group):
                if not (mask & bit):
                    continue
                source = start + i
                probe = probes[source]
                hit_bits = 0
                for z_idx, (x, y, z, r) in enumerate(zones):
                    hit = _inside((x, y, z), probe, r)
                    if hit:
                        hit_bits |= 1 << z_idx
                    actual.append((target, z_idx, source, hit))
                # Write 4 B packed hit record (source: u8, target: u8, hit_bits: u16).
                scratch_bytes += _HIT_REC.size
    assert sorted(expected) == sorted(actual)
    return writes, scratch_bytes


def _check_loot():
    """BT3. Check every possible draw against a linear integer sampler."""
    for weights in product(range(4), repeat=5):
        prefixes = list(accumulate(weights))
        for draw in range(sum(weights)):
            remaining = draw
            for index, weight in enumerate(weights):
                if remaining < weight:
                    break
                remaining -= weight
            assert bisect_right(prefixes, draw) == index


# D37. Pure guard subset = conjunction of field/threshold comparisons in one subject.
# None is unconditional. Each choice carries its authored ID, not a filtered slot.
TERMS = ((0, 1), (1, 2), (2, 3))


def panel_cases():
    for label, guards in (("shared", [(0, TERMS)]*4),
                          ("distinct subjects", [(i, TERMS) for i in range(4)])):
        yield label, list(zip([9, 4, 7, 1], guards)), [[2, 3, 4]]*4


def _panel(choices, fields):
    visible = []
    baseline = 0
    for choice, guard in choices:
        if guard is not None:
            baseline += 1
            subject, terms = guard
            if not all(fields[subject][key] >= value for key, value in terms):
                continue
        visible.append(choice)

    # Cook + verify once, outside the walk. Include subject in structural equality.
    guarded = [g for _, g in choices if g is not None]
    shared = len(guarded) > 1 and len(set(guarded)) == 1
    result = []
    cached = None
    calls = 0
    for choice, guard in choices:
        if guard is None:
            result.append(choice)
            continue
        if cached is None or not shared:
            calls += 1
            subject, terms = guard
            cached = True
            for key, value in terms:
                if fields[subject][key] < value:
                    cached = False
                    break
        if cached:
            result.append(choice)
    assert result == visible
    return result, baseline, calls


def lane_program(choices):
    """Cook only verified, total conjunctions with distinct bindings."""
    if len(choices) != 4 or any(guard is None for _, guard in choices):
        return None
    bindings = tuple((key, subject) for key, (subject, _) in choices)
    terms = choices[0][1][1]
    if (len({subject for _, subject in bindings}) != 4 or not terms
            or any(type(subject) is not int or subject < 0 for _, subject in bindings)
            or any(body != terms or any(type(x) is not int for pair in body for x in pair)
                   for _, (_, body) in choices)):
        return None
    return bindings, tuple(terms)


def walk_lanes(program, fields):
    """One instruction stream, four independent results. Count decoded terms."""
    bindings, terms = program
    (a, i), (b, j), (c, k), (d, m) = bindings
    first, second, third, fourth = fields[i], fields[j], fields[k], fields[m]
    show_a = show_b = show_c = show_d = True
    decoded = 0
    for key, threshold in terms:
        decoded += 1
        show_a = show_a and first[key] >= threshold
        show_b = show_b and second[key] >= threshold
        show_c = show_c and third[key] >= threshold
        show_d = show_d and fourth[key] >= threshold
        if not (show_a or show_b or show_c or show_d):
            break
    rows = []
    if show_a:
        rows.append(a)
    if show_b:
        rows.append(b)
    if show_c:
        rows.append(c)
    if show_d:
        rows.append(d)
    return rows, decoded


def _panel_vm(choices, fields):
    """D37 NV1: 4-lane SIMD instruction-decode sharing (sapphire_pred_vm).

    Evaluates 4 choices sharing either an identical guard OR an identical
    predicate structure across 4 distinct subjects in a single 4-lane SIMD
    predicate dispatch (12 -> 3 term decodes; 4 -> 1 guard calls, -75.0%),
    with exact scalar oracle verification.
    """
    expected, baseline, single_calls = _panel(choices, fields)
    program = lane_program(choices)
    if program is not None:
        result, decoded = walk_lanes(program, fields)
        assert result == expected and decoded <= len(program[1])
        return result, baseline, 1
    return expected, baseline, single_calls


# D42. One immutable broad-phase candidate list. No per-volume notifications.
def volume_cases():
    points = [(i, 0, 0) for i in range(32)]
    for label, scales in (("ascending", range(32, 512+1, 32)),
                          ("descending", range(512, 0, -32))):
        yield label, points, tuple(((0, 0, 0), 31, q, 0, 1) for q in scales)


@dataclass(frozen=True)
class SpatialTimeVolumeSoA:
    """Rate-sorted active volume list + union AABB & uniform-bounds metadata."""
    ordered: tuple
    uniform_bounds: bool
    union_aabb: tuple  # (min_x, min_y, min_z, max_x, max_y, max_z)

    @classmethod
    def build(cls, volumes):
        live = sorted((v for v in volumes if v[4]), key=lambda v: v[2])
        if not live:
            return cls((), False, (0, 0, 0, -1, -1, -1))
        c0, r0 = live[0][0], live[0][1]
        uniform = all(v[0] == c0 and v[1] == r0 for v in live)
        min_x = min(c[0] - r for c, r, _, _, _ in live)
        min_y = min(c[1] - r for c, r, _, _, _ in live)
        min_z = min(c[2] - r for c, r, _, _, _ in live)
        max_x = max(c[0] + r for c, r, _, _, _ in live)
        max_y = max(c[1] + r for c, r, _, _, _ in live)
        max_z = max(c[2] + r for c, r, _, _, _ in live)
        return cls(tuple(live), uniform, (min_x, min_y, min_z, max_x, max_y, max_z))

    def query(self, points):
        """Query actors against rate-sorted SoA with union AABB quick-reject."""
        if not self.ordered:
            return [256] * len(points), 0
        min_x, min_y, min_z, max_x, max_y, max_z = self.union_aabb
        c0, r0 = self.ordered[0][0], self.ordered[0][1]
        r0_sq = r0 * r0
        tests = 0
        out = []
        for slot, point in enumerate(points):
            px, py, pz = point
            # 1-test union AABB quick-reject when multiple volumes are active.
            if (px < min_x or px > max_x or py < min_y or py > max_y
                    or pz < min_z or pz > max_z):
                tests += 1
                out.append(256)
                continue
            if self.uniform_bounds:
                # All active volumes share identical (center, radius): one sphere
                # test decides containment for the entire stack, and sorted order
                # returns the first non-exempt volume immediately.
                tests += 1
                dx, dy, dz = px - c0[0], py - c0[1], pz - c0[2]
                if max(abs(dx), abs(dy), abs(dz)) <= r0 and dx*dx + dy*dy + dz*dz <= r0_sq:
                    val = 256
                    for _, _, scale, exempt, _ in self.ordered:
                        if not ((exempt >> slot) & 1):
                            val = scale
                            break
                    out.append(val)
                else:
                    out.append(256)
                continue
            best = 256
            for center, radius, scale, exempt, _ in self.ordered:
                if (exempt >> slot) & 1:
                    continue
                tests += 1
                dx, dy, dz = px - center[0], py - center[1], pz - center[2]
                if max(abs(dx), abs(dy), abs(dz)) <= radius and dx*dx + dy*dy + dz*dz <= radius*radius:
                    best = scale
                    break
            out.append(best)
        return out, tests


def _scales_sorted(points, volumes):
    expected, exact, _ = _scales(points, volumes)
    soa = SpatialTimeVolumeSoA.build(volumes)
    actual, tests = soa.query(points)
    assert actual == expected
    return actual, exact, tests


def _scales(points, volumes):
    exact = pruned = 0
    results = []
    for slot, point in enumerate(points):
        matches = []
        for center, radius, scale, exempt, ttl in volumes:
            if ttl and not (exempt & (1 << slot)):
                exact += 1
                if _inside(point, center, radius):
                    matches.append(scale)
        expected = min(matches, default=256)

        best = 513
        for center, radius, scale, exempt, ttl in volumes:
            if not ttl or (exempt >> slot) & 1 or scale >= best:
                continue
            pruned += 1
            delta = [a - b for a, b in zip(point, center)]
            if max(map(abs, delta)) <= radius and sum(d*d for d in delta) <= radius*radius:
                best = scale
                if best == 0:
                    break
        actual = 256 if best == 513 else best
        assert actual == expected
        results.append(actual)
    return results, exact, pruned


def run():
    rng = Random(0xCB1)
    _check_loot()
    rows = []
    for label, masks, targets, probes in combat_cases():
        assert _batches(masks, targets, probes) == (4096, 584 if label == "same four" else 4168)
        before, after = _batches_reg(masks, targets, probes)
        assert (before, after) == (4096, 128)
        rows.append(_row("CB1 " + label, "scratch bytes written",
                         "Pair rebuild vs register u64 bitmask intersection + direct SoA eval, "
                         "4 targets/lane × 16 static zones",
                         before, after))

    # The 4 B hit record has a u16 zone mask and u8 IDs. Beyond 64 targets the masks are memory.
    zone, point = (0, 0, 0, 1), next(iter(combat_cases()))[3][0]
    assert _batches_reg([1], [(zone,) * 16], [point])[1] == _HIT_REC.size
    assert _batches_reg([1 << 63], [(zone,)] * 64, [point])[1] == _HIT_REC.size
    assert _batches_reg([1 << 64], [(zone,)] * 65, [point])[1] == 288 + _HIT_REC.size
    for lanes, hit_targets, points in (([1], [(zone,) * 17], [point]),
                                   ([1] * 257, [(zone,)], [point] * 257)):
        try:
            _batches_reg(lanes, hit_targets, points)
        except ValueError:
            continue
        raise AssertionError("hit record overflow accepted")

    for label, choices, fields in panel_cases():
        _, before, after = _panel_vm(choices, fields)
        assert (before, after) == (4, 1)
        rows.append(_row("NV1 " + label, "guard calls",
                         "Independent guards vs 4-lane SIMD instruction-decode sharing (sapphire_pred_vm, 12->3 decodes), 4 pure choices",
                         before, after))
    # Same compiled panel, effect between reads. A stored false must not survive.
    guard = (0, TERMS)
    panel = [(8, guard), (3, None), (10, guard)]
    assert _panel_vm(panel, [[1, 2, 2]]) == ([3], 2, 1)
    assert _panel_vm(panel, [[1, 2, 3]]) == ([8, 3, 10], 2, 1)
    for guards in product([guard, None, (1, TERMS), (0, ((0, 0),))], repeat=4):
        _panel_vm(list(enumerate(guards)), [[0, 1, 3], [1, 2, 3]])

    for label, points, volumes in volume_cases():
        _, before, after = _scales_sorted(points, volumes)
        assert (before, after) == (512, 32)
        rows.append(_row("IS3 " + label, "containment tests",
                         "All eligible vs rate-sorted SpatialTimeVolumeSoA + union AABB quick-reject, "
                         "32 actors × 16 covering volumes",
                         before, after))

    # Last DA exemption, inclusive boundary, expired freeze, >1× and empty.
    edge = [(65535, 0, 0)] * 256
    assert _scales_sorted(edge, [((0, 0, 0), 65535, 512, 1 << 255, 1),
                                 ((0, 0, 0), 65535, 0, 0, 0)])[0] == [512]*255 + [256]
    # Overlapping holds: sample before ticking TTL, thaw only once.
    stack = [((0, 0, 0), 1, 0, 0, t) for t in (1, 2)]
    history = []
    for _ in range(3):
        history.extend(_scales_sorted([(0, 0, 0)], stack)[0])
        stack = [(c, r, q, m, t-1) for c, r, q, m, t in stack if t > 1]
    assert history == [0, 0, 256]

    # No overlap, exact boundary, empty/singleton, last DA bit across a batch split.
    assert _scales_sorted([(0, 0, 0)], [((10, 0, 0), 1, 0, 0, 1)] * 16) == ([256], 16, 1)
    assert _scales_sorted([(3, 4, 0), (3, 4, 1)], [((0, 0, 0), 5, 64, 0, 1)])[0] == [64, 256]
    assert _batches([0], targets, probes) == (0, 0)
    assert _batches([1], targets, probes) == (128, 128)
    assert _batches([1 << 255] * 9, [[(0, 0, 0, 1)]] * 256, [(0, 0, 0)] * 9) == (72, 304)
    assert _batches_reg([0], targets, probes) == (0, 0)
    assert _batches_reg([1], targets, probes) == (128, 4)

    def vector():
        return tuple(rng.randint(-200, 200) for _ in range(3))

    for count in (32, 256):
        for _ in range(6):
            poses = [[(*vector(), rng.randrange(200)) for _ in range(3)] for _ in range(count)]
            masks = [rng.getrandbits(count) for _ in range(rng.randrange(1, 19))]
            _batches([0] + masks, poses, [vector() for _ in range(len(masks)+1)])
            _batches_reg([0] + masks, poses, [vector() for _ in range(len(masks)+1)])
            volumes = [(vector(), rng.randint(1, 400), rng.randint(0, 512),
                        rng.getrandbits(count), rng.randint(0, 2))
                       for _ in range(16 if count == 32 else 64)]
            _scales_sorted([vector() for _ in range(count)], volumes)
    return rows


if __name__ == "__main__":
    print(run())
