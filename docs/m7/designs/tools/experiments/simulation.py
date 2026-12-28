"""Receipt-local cue storage. Compare active published bytes, never CPU time.

The explicit control has a 32-byte header + 72 bytes per occupied event.
Both layouts reserve 13,856 bytes for each 192-cue page at admission. Gaps
are neither published nor included in the active-byte metric. Keys, input
records and runtime lease metadata are common. Python models the layouts,
not the runtime allocator or release/acquire synchronization.
"""
from math import isfinite, sqrt
from random import Random
from struct import Struct

LIMIT = 192
NONE = 255
HEADER = Struct("<QQQI4B")  # run, epoch, tick, sequence base, count, clocks, hits, form
ROW = Struct("<QIBBBB")     # name, actor, clock index, hit index, outcome, reserved
CLOCK = Struct("<QQ")       # local and move time, exact subticks
HIT = Struct("<9IHBB")        # target, 6 float bit patterns, damage, poise, stop, box, weight (40 B)
HIT_F32 = Struct("<I6fIIHBB")  # same 40 B HIT layout with IEEE-754 f32 world pos + unit normal
assert HIT_F32.size == HIT.size
FLAT = Struct("<QQQIB3x40s")
CLOCKS = HEADER.size + LIMIT * ROW.size
HITS = CLOCKS + LIMIT * CLOCK.size
CAPACITY = HITS + LIMIT * HIT.size

# Compact 24 B full-field SoA cue page (48 B header incl. 64-bit base clocks,
# 6 B row with u16 CueId + u16 actor slot, 8 B u32 clock deltas, 10 B quantized
# hit preserving all 13 hit fields: target, 3D pos, unit normal, dmg, poise, stop, box, weight, tag).
# One canonical tick is 125 * 2^17 subticks, so a u32 delta spans 262 ticks. A page
# with a wider span, an empty page and a page that would not be smaller use the flat form.
# Admission still reserves the flat page (13,856 B), because any page may need it.
SUBTICKS_PER_TICK = 125 << 17        # DyadicClockQ40_24 at 60 Hz: 16,384,000
COMPACT_BASE_CLOCK = Struct("<QQ")  # 64-bit tick base (local_base, move_base) = 16 B
COMPACT_HDR_SIZE = HEADER.size + COMPACT_BASE_CLOCK.size  # 48 B
COMPACT_ROW = Struct("<HHBB")       # cue_id: u16, actor_slot: u16, clock_idx: u8, hit_ref: u8 (6 B)
COMPACT_CLOCK = Struct("<II")       # local_delta: u32, move_delta: u32 (8 B)
COMPACT_HIT_SIZE = 10               # 80-bit packed hit preserving all 13 fields (10 B)
COMPACT_CLOCKS = COMPACT_HDR_SIZE + LIMIT * COMPACT_ROW.size
COMPACT_HITS = COMPACT_CLOCKS + LIMIT * COMPACT_CLOCK.size
COMPACT_CAPACITY = COMPACT_HITS + LIMIT * COMPACT_HIT_SIZE


def _check(valid):
    if not valid:
        raise ValueError("invalid cue page")


def _span(key, count):
    _check(type(key) is tuple and len(key) == 4 and all(
        type(v) is int and 0 <= v < 1 << 64 for v in key))
    _check(type(count) is int and 0 <= count <= LIMIT
           and key[3] < 1 << 32 and key[3] + count <= 1 << 32)


def _bytes(view, size):
    _check(type(view) in (bytes, bytearray, memoryview))
    view = memoryview(view)
    _check(view.c_contiguous and view.nbytes == size)
    return view.cast("B")


def _poisoned(slab, *gaps):
    """The writer leaves 0xCD in every byte that a page does not use."""
    _check(all(slab[a:b].count(0xCD) == b - a for a, b in gaps))


def _flat(events, key):
    """Control stores absent hits as zero, with an explicit absence tag."""
    data = bytearray(HEADER.pack(*key, len(events), 0, 0, 0))
    for actor, name, local, move, hit in events:
        tag, payload = (NONE, bytes(40)) if hit is None else hit
        data.extend(FLAT.pack(name, local, move, actor, tag, bytes(payload)))
    return bytes(data)


def _read_flat(page, key, expected_count):
    """Validate a published flat page. It is the lossless form of a compact cue page."""
    _span(key, expected_count)
    page = _bytes(page, HEADER.size + expected_count * FLAT.size)
    *stored, count, nclock, nhit, form = HEADER.unpack_from(page)
    _check(tuple(stored) == key and (count, nclock, nhit, form) == (expected_count, 0, 0, 0))
    result = []
    for i in range(count):
        row = bytes(page[HEADER.size + i * FLAT.size:HEADER.size + (i + 1) * FLAT.size])
        name, local, move, actor, tag, payload = FLAT.unpack(row)
        _check(actor != 0 and not any(row[29:32]))
        if tag == NONE:
            _check(not any(payload))
            hit = None
        else:
            fields = HIT.unpack(payload)
            _check(tag < 4 and fields[0] != 0 and fields[-1] < 3)
            hit = tag, payload
        result.append((actor, name, local, move, hit))
    return result


def _encode(events, key):
    """One forward writer, no look-ahead or dictionary. Poison old tails."""
    count = len(events)
    _span(key, count)
    slab = bytearray([0xCD]) * CAPACITY
    previous = None
    nclock = nhit = 0
    for i, (actor, name, local, move, hit) in enumerate(events):
        _check(type(actor) is int and 0 < actor <= 0xFFFFFFFF and all(
            type(v) is int and 0 <= v < 1 << 64 for v in (name, local, move)))
        if (local, move) != previous:
            previous = local, move
            CLOCK.pack_into(slab, CLOCKS + nclock * CLOCK.size, local, move)
            nclock += 1
        ref = tag = NONE
        if hit is not None:
            tag, payload = hit
            _check(type(tag) is int and 0 <= tag < 4)
            payload = _bytes(payload, HIT.size)
            fields = HIT.unpack(payload)
            _check(fields[0] != 0 and fields[-1] < 3)
            ref = nhit
            HIT.pack_into(slab, HITS + nhit * HIT.size, *fields)
            nhit += 1
        ROW.pack_into(slab, HEADER.size + i * ROW.size,
                      name, actor, nclock - 1, ref, tag, 0)
    HEADER.pack_into(slab, 0, *key, count, nclock, nhit, 1)
    return slab, HEADER.size + count * ROW.size + nclock * CLOCK.size + nhit * HIT.size


def _read(slab, key, expected_count):
    """Validate against the pinned receipt before exposing even the first event."""
    _span(key, expected_count)
    slab = bytes(_bytes(slab, CAPACITY))
    *stored, count, nclock, nhit, form = HEADER.unpack_from(slab)
    _check(tuple(stored) == key and form == 1 and count == expected_count <= LIMIT)
    _check(key[3] + count <= 1 << 32 and nclock <= count and nhit <= count)
    seen_clocks = seen_hits = 0
    previous = None
    result = []
    for i in range(count):
        name, actor, clock, ref, tag, padding = ROW.unpack_from(slab, HEADER.size + i * ROW.size)
        _check(actor != 0 and padding == 0 and clock < nclock)
        pair = CLOCK.unpack_from(slab, CLOCKS + clock * CLOCK.size)
        if previous != pair:
            seen_clocks += 1
            previous = pair
        _check(clock + 1 == seen_clocks)
        hit = None
        if ref != NONE:
            _check(ref == seen_hits and ref < nhit and tag < 4)
            start = HITS + ref * HIT.size
            payload = slab[start:start + HIT.size]
            fields = HIT.unpack(payload)
            _check(fields[0] != 0 and fields[-1] < 3)
            hit = tag, payload
            seen_hits += 1
        else:
            _check(tag == NONE)
        result.append((actor, name, *pair, hit))
    _check((seen_clocks, seen_hits) == (nclock, nhit))
    _poisoned(slab, (HEADER.size + count * ROW.size, CLOCKS), (CLOCKS + nclock * CLOCK.size, HITS),
              (HITS + nhit * HIT.size, CAPACITY))
    return result


MISSING = 65535
OURS, THEIRS = 1, 2     # M6 W27 Side. None: the row has no side or the subject has none.
# Full cue name, then twelve row ordinals: {no side, Ours, Theirs} x {Light, Medium, Heavy, no weight}.
ROUTE = Struct("<Q12H")
SELECTORS = 12


def _row(row):
    """Check one (name, weight, side) row and return its name and selector column."""
    if type(row) is not tuple or len(row) != 3:
        raise ValueError("invalid selector")
    name, weight, side = row
    if (type(name) is not int or not 0 <= name < 1 << 64
            or (weight is not None and (type(weight) is not int or not 0 <= weight < 3))
            or (side is not None and (type(side) is not int or side not in (OURS, THEIRS)))):
        raise ValueError("invalid selector")
    return name, column(weight, side)


def column(weight, side):
    """Position of one validated selector or lookup in a twelve-entry record."""
    return (side or 0) * 4 + (3 if weight is None else weight)


def fill_selectors(slots, absent):
    """Expand fallbacks after every row is placed, in the order of M6 find_row:
    side and weight, then side, then weight, then neither."""
    exact = list(slots)
    for side in range(3):
        for weight in range(4):
            for i in (side * 4 + weight, side * 4 + 3, weight, 3):
                if exact[i] != absent:
                    slots[side * 4 + weight] = exact[i]
                    break


def find_once(rows, name, weight, side=None):
    """No index. Keep the best matching row by (side set, weight set), as M6 find_row does.
    Selectors are unique, so stop at a row that names both requested values."""
    best, rank = None, (False, False)
    for i, (candidate, w, s) in enumerate(rows):
        if candidate == name and (w is None or w == weight) and (s is None or s == side):
            if (w, s) == (weight, side):
                return i, i+1
            if best is None or (s is not None, w is not None) > rank:
                best, rank = i, (s is not None, w is not None)
    return best, len(rows)


class Routes:
    """Optional immutable Stage index for one resolved M6-shaped table.

    Build and validate outside the release pump. The Python sorting workspace
    models a separate permutation of row ordinals. A miss still counts a cue.
    """
    __slots__ = ("generation", "data")

    def __init__(self, generation, rows, credit=MISSING * ROUTE.size):
        if (generation is None or type(rows) is not tuple or len(rows) > MISSING
                or type(credit) is not int or credit < 0):
            raise ValueError("invalid cue table")
        columns = [_row(row)[1] for row in rows]
        order = sorted(range(len(rows)), key=lambda i: rows[i][0])
        data = bytearray()
        first = 0
        while first < len(order):
            name = rows[order[first]][0]
            slots = [MISSING] * SELECTORS
            while first < len(order) and rows[order[first]][0] == name:
                index = order[first]
                if slots[columns[index]] != MISSING:
                    raise ValueError("duplicate selector")
                slots[columns[index]] = index
                first += 1
            fill_selectors(slots, MISSING)
            if len(data) + ROUTE.size > credit:
                raise BufferError("insufficient route storage")
            data.extend(ROUTE.pack(name, *slots))
        self.generation = generation
        self.data = bytes(data)

    def find(self, generation, name, weight, side=None):
        """Input from a validated receipt. Return ordinal and whole-name probes."""
        if generation is not self.generation:
            raise ValueError("stale route table")
        lo, hi, probes = 0, len(self.data) // ROUTE.size, 0
        while lo < hi:
            mid = (lo + hi) // 2
            row = ROUTE.unpack_from(self.data, mid * ROUTE.size)
            probes += 1
            if name == row[0]:
                ordinal = row[1 + column(weight, side)]
                return (None if ordinal == MISSING else ordinal), probes
            if name < row[0]:
                hi = mid
            else:
                lo = mid + 1
        return None, probes


class InternedRoutes:
    """Cook-time dense u16 CueId layout directly inside the cooked cue table.

    At cook time, authored cue rows are laid out in contiguous 12-slot groups
    ({no side, Ours, Theirs} x {Light, Medium, Heavy, no weight}) indexed directly
    by cue_id * 12 + side * 4 + weight inside the cooked cue asset itself
    (`cooked_rows`). There is NO separate runtime lookup index or side LUT: Stage
    indexes `cooked_rows` directly (0 name probes, 0 B separate runtime index).
    The cooked asset itself holds 24 B of ordinals for each cue name.
    """
    __slots__ = ("generation", "name_to_id", "id_to_name", "cooked_rows", "runtime_index_bytes")

    def __init__(self, generation, rows):
        if generation is None or type(rows) is not tuple or len(rows) > MISSING:
            raise ValueError("invalid cue table")
        name_to_id = {}
        id_to_name = []
        groups = []
        for index, row in enumerate(rows):
            name, slot = _row(row)
            cue_id = name_to_id.get(name)
            if cue_id is None:
                cue_id = len(groups)
                if cue_id >= MISSING:
                    raise ValueError("cue id overflow")
                name_to_id[name] = cue_id
                id_to_name.append(name)
                groups.append([None] * SELECTORS)
            if groups[cue_id][slot] is not None:
                raise ValueError("duplicate selector")
            groups[cue_id][slot] = index
        # Materialize the fallbacks into unbound slots directly in the cooked table.
        cooked = []
        for slots in groups:
            fill_selectors(slots, None)
            cooked.extend(slots)
        self.generation = generation
        self.name_to_id = name_to_id
        self.id_to_name = tuple(id_to_name)
        self.cooked_rows = tuple(cooked)
        self.runtime_index_bytes = 0  # Direct cooked-table layout; no side index.

    def intern(self, name):
        """Cook-time symbol -> u16 CueId resolution (MISSING if absent from cooked table)."""
        return self.name_to_id.get(name, MISSING)

    def resolve(self, generation, cue_id, weight, side=None):
        """Runtime O(1) direct cooked-table indexing: 0 name probes."""
        if generation is not self.generation:
            raise ValueError("stale route table")
        if cue_id == MISSING:
            return None, 0
        return self.cooked_rows[cue_id * SELECTORS + column(weight, side)], 0


def _oct_encode(nx, ny, nz):
    """Encode a 3D unit normal into 2 signed 5-bit octahedral coordinates [-15..15]."""
    inv_l1 = 1.0 / (abs(nx) + abs(ny) + abs(nz))
    ox, oy = nx * inv_l1, ny * inv_l1
    if nz < 0.0:
        ox, oy = ((1.0 - abs(oy)) * (1.0 if ox >= 0.0 else -1.0),
                  (1.0 - abs(ox)) * (1.0 if oy >= 0.0 else -1.0))
    qx = max(-15, min(15, int(round(ox * 15.0))))
    qy = max(-15, min(15, int(round(oy * 15.0))))
    return qx, qy


def _oct_decode(qx, qy):
    """Decode 2 signed 5-bit octahedral coordinates back into a 3D unit normal."""
    ox, oy = qx / 15.0, qy / 15.0
    nz = 1.0 - abs(ox) - abs(oy)
    if nz < 0.0:
        nx = (1.0 - abs(oy)) * (1.0 if ox >= 0.0 else -1.0)
        ny = (1.0 - abs(ox)) * (1.0 if oy >= 0.0 else -1.0)
    else:
        nx, ny = ox, oy
    inv_len = 1.0 / sqrt(nx * nx + ny * ny + nz * nz)
    return nx * inv_len, ny * inv_len, nz * inv_len


COMPACT_FULL_HIT_SENTINEL = b"\x00\x00"  # target == 0 is forbidden in 10 B compact hits -> marks 43 B lossless escape


def _pack_compact_hit(tag, payload, *, origin=(0.0, 0.0, 0.0)):
    """Pack all 13 target-local HIT fields into 10 bytes (80 bits) relative to `origin`.

    Returns `bytes` (10 B) when target-local offset fits [-10.24 m, +10.22 m] and
    all quantized fields are in-range; returns `None` when any coordinate or field
    exceeds compact range, or the normal is zero, so the caller falls back cleanly to a
    lossless 40 B HIT row.
    """
    target, x, y, z, nx, ny, nz, damage, poise, stop, box, weight = HIT_F32.unpack(payload)
    if not (0 < target < 4096 and 0 <= damage < 1024 and 0 <= poise < 64
            and 0 <= stop < 16 and 0 <= box < 16 and 0 <= weight < 3 and 0 <= tag < 4
            and (nx or ny or nz)):
        return None
    qx = int(round((x - origin[0]) * 50.0))
    qy = int(round((y - origin[1]) * 50.0))
    qz = int(round((z - origin[2]) * 50.0))
    if not (-512 <= qx <= 511 and -512 <= qy <= 511 and -512 <= qz <= 511):
        return None
    onx, ony = _oct_encode(nx, ny, nz)
    word = (target
            | ((qx & 0x3FF) << 12)
            | ((qy & 0x3FF) << 22)
            | ((qz & 0x3FF) << 32)
            | ((onx & 0x1F) << 42)
            | ((ony & 0x1F) << 47)
            | (damage << 52)
            | (poise << 62)
            | (stop << 68)
            | (box << 72)
            | (weight << 76)
            | (tag << 78))
    return word.to_bytes(COMPACT_HIT_SIZE, "little")


def _check_full_hit(tag, payload):
    """Limits of a hit in either form. The 43 B record and the flat row store the fields as they are."""
    _check(type(tag) is int and 0 <= tag < 4)
    fields = HIT_F32.unpack(_bytes(payload, HIT_F32.size))
    _check(fields[0] != 0 and fields[-1] < 3 and all(map(isfinite, fields[1:7])))


def _unpack_compact_hit(raw, *, origin=(0.0, 0.0, 0.0)):
    """Unpack all 13 target-local HIT fields back into (tag, 40 B HIT_F32 payload)."""
    word = int.from_bytes(raw, "little")
    target = word & 0xFFF
    def _sext(val, bits):
        sign = 1 << (bits - 1)
        return (val & (sign - 1)) - (val & sign)
    x = origin[0] + _sext((word >> 12) & 0x3FF, 10) / 50.0
    y = origin[1] + _sext((word >> 22) & 0x3FF, 10) / 50.0
    z = origin[2] + _sext((word >> 32) & 0x3FF, 10) / 50.0
    onx = _sext((word >> 42) & 0x1F, 5)
    ony = _sext((word >> 47) & 0x1F, 5)
    nx, ny, nz = _oct_decode(onx, ony)
    damage = (word >> 52) & 0x3FF
    poise = (word >> 62) & 0x3F
    stop = (word >> 68) & 0xF
    box = (word >> 72) & 0xF
    weight = (word >> 76) & 0x3
    tag = (word >> 78) & 0x3
    _check(target != 0 and weight < 3 and -16 not in (onx, ony))
    return tag, HIT_F32.pack(target, x, y, z, nx, ny, nz, damage, poise, stop, box, weight)


def _encode_compact(events, key, name_to_id, *, origin=(0.0, 0.0, 0.0)):
    """Encode full-field 24 B SoA cue page with lossless 64-bit base+delta clocks and u16 CueId.

    Hits within target-local [-10.24, +10.22] m use 10 B compact slots; any hit
    exceeding compact coordinate or field range automatically escapes to a lossless
    43 B (2 B marker + 1 B tag + 40 B HIT_F32) overflow record without silent truncation.
    Return the flat form when the page is empty, when a clock delta exceeds u32 or when
    the compact page is not smaller. Every row has the same limits in both forms: a u16
    actor slot, a name with a u16 CueId and a valid 40 B hit.
    """
    count = len(events)
    _span(key, count)
    for actor, name, local, move, hit in events:
        _check(type(actor) is int and 0 < actor <= 0xFFFF and all(
            type(v) is int and 0 <= v < 1 << 64 for v in (name, local, move)))
        cue_id = name_to_id.get(name)
        _check(type(cue_id) is int and 0 <= cue_id <= 0xFFFF)
        if hit is not None:
            _check_full_hit(*hit)
    if not count:
        flat = _flat(events, key)
        return flat, len(flat)
    slab = bytearray([0xCD]) * (COMPACT_CAPACITY + count * (1 + HIT_F32.size))
    base_local = min((e[2] for e in events), default=0)
    base_move = min((e[3] for e in events), default=0)
    COMPACT_BASE_CLOCK.pack_into(slab, HEADER.size, base_local, base_move)
    previous = None
    nclock = nhit = 0
    hit_cursor = COMPACT_HITS
    for i, (actor, name, local, move, hit) in enumerate(events):
        dl = local - base_local
        dm = move - base_move
        if dl > 0xFFFFFFFF or dm > 0xFFFFFFFF:
            flat = _flat(events, key)
            return flat, len(flat)
        if (dl, dm) != previous:
            previous = (dl, dm)
            COMPACT_CLOCK.pack_into(slab, COMPACT_CLOCKS + nclock * COMPACT_CLOCK.size, dl, dm)
            nclock += 1
        ref = NONE
        if hit is not None:
            tag, payload = hit
            ref = nhit
            packed_hit = _pack_compact_hit(tag, payload, origin=origin)
            if packed_hit is not None:
                slab[hit_cursor:hit_cursor + COMPACT_HIT_SIZE] = packed_hit
                hit_cursor += COMPACT_HIT_SIZE
            else:
                # Lossless overflow fallback: 2 B sentinel (target==0) + 1 B tag + 40 B full HIT_F32
                slab[hit_cursor:hit_cursor + 2] = COMPACT_FULL_HIT_SENTINEL
                slab[hit_cursor + 2] = tag
                slab[hit_cursor + 3:hit_cursor + 3 + HIT_F32.size] = payload
                hit_cursor += 3 + HIT_F32.size
            nhit += 1
        COMPACT_ROW.pack_into(slab, COMPACT_HDR_SIZE + i * COMPACT_ROW.size,
                              name_to_id[name], actor, nclock - 1, ref)
    HEADER.pack_into(slab, 0, *key, count, nclock, nhit, 2)
    hit_bytes = hit_cursor - COMPACT_HITS
    active = (COMPACT_HDR_SIZE + count * COMPACT_ROW.size
              + nclock * COMPACT_CLOCK.size + hit_bytes)
    if active >= HEADER.size + count * FLAT.size:
        flat = _flat(events, key)
        return flat, len(flat)
    return slab, active


def _read_compact(slab, key, expected_count, id_to_name, *, origin=(0.0, 0.0, 0.0)):
    """Validate and reconstruct full (actor, name, local, move, hit) events from a compact SoA page
    or from the flat form that replaces it."""
    _span(key, expected_count)
    _check(type(slab) in (bytes, bytearray, memoryview))
    slab = memoryview(slab)
    _check(slab.c_contiguous and slab.nbytes >= HEADER.size)
    if slab.cast("B")[HEADER.size - 1] == 0:
        slab = bytes(_bytes(slab, HEADER.size + expected_count * FLAT.size))
        result = _read_flat(slab, key, expected_count)
        # The writer checks each row and picks the form, so these rows must give this page.
        name_to_id = {name: i for i, name in enumerate(id_to_name)}
        _check(_encode_compact(result, key, name_to_id, origin=origin)[0] == slab)
        return result
    _check(expected_count > 0)  # An empty page is flat.
    slab = bytes(_bytes(slab, COMPACT_CAPACITY + expected_count * (1 + HIT_F32.size)))
    *stored, count, nclock, nhit, form = HEADER.unpack_from(slab)
    _check(tuple(stored) == key and form == 2 and count == expected_count <= LIMIT)
    _check(key[3] + count <= 1 << 32 and nclock <= count and nhit <= count)
    base_local, base_move = COMPACT_BASE_CLOCK.unpack_from(slab, HEADER.size)
    seen_clocks = seen_hits = 0
    hit_cursor = COMPACT_HITS
    low_local = low_move = 0xFFFFFFFF
    previous = None
    result = []
    for i in range(count):
        cue_id, actor, clock, ref = COMPACT_ROW.unpack_from(
            slab, COMPACT_HDR_SIZE + i * COMPACT_ROW.size)
        _check(actor != 0 and clock < nclock and cue_id < len(id_to_name))
        dl, dm = COMPACT_CLOCK.unpack_from(slab, COMPACT_CLOCKS + clock * COMPACT_CLOCK.size)
        if previous != (dl, dm):
            seen_clocks += 1
            previous = (dl, dm)
        _check(clock + 1 == seen_clocks and base_local + dl < 1 << 64 and base_move + dm < 1 << 64)
        low_local, low_move = min(low_local, dl), min(low_move, dm)
        hit = None
        if ref != NONE:
            _check(ref == seen_hits and ref < nhit)
            # At most 43 B for each of the count rows, so this stays inside the slab.
            if slab[hit_cursor:hit_cursor + 2] == COMPACT_FULL_HIT_SENTINEL:
                tag = slab[hit_cursor + 2]
                payload = slab[hit_cursor + 3:hit_cursor + 3 + HIT_F32.size]
                _check_full_hit(tag, payload)
                _check(_pack_compact_hit(tag, payload, origin=origin) is None)
                hit = (tag, payload)
                hit_cursor += 3 + HIT_F32.size
            else:
                hit = _unpack_compact_hit(slab[hit_cursor:hit_cursor + COMPACT_HIT_SIZE], origin=origin)
                hit_cursor += COMPACT_HIT_SIZE
            seen_hits += 1
        result.append((actor, id_to_name[cue_id], base_local + dl, base_move + dm, hit))
    _check((seen_clocks, seen_hits) == (nclock, nhit))
    # The bases are the page minima, and a page that is not smaller than the flat form is flat.
    rows_end = COMPACT_HDR_SIZE + count * COMPACT_ROW.size
    clocks_end = COMPACT_CLOCKS + nclock * COMPACT_CLOCK.size
    active = rows_end + clocks_end - COMPACT_CLOCKS + hit_cursor - COMPACT_HITS
    _check(low_local == low_move == 0 and active < HEADER.size + count * FLAT.size)
    _poisoned(slab, (rows_end, COMPACT_CLOCKS), (clocks_end, COMPACT_HITS), (hit_cursor, len(slab)))
    return result


def _world_events(rng, count, run, hit_period, tick=0):
    """Generate realistic world-space cue events with full 64-bit tick-local clocks & unit normals."""
    base_local = (1 << 40) + tick * SUBTICKS_PER_TICK
    base_move = (1 << 39) + tick * SUBTICKS_PER_TICK
    out = []
    for index in range(count):
        if index % run == 0:
            clock = (base_local + (index // run) * 197, base_move + (index // run) * 173)
        hit = None
        if hit_period and index % hit_period == 0:
            x = rng.uniform(-9.5, 9.5)
            y = rng.uniform(-9.5, 9.5)
            z = rng.uniform(-9.5, 9.5)
            nx, ny, nz = rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0), rng.uniform(-1.0, 1.0)
            norm = sqrt(nx * nx + ny * ny + nz * nz) or 1.0
            nx, ny, nz = nx / norm, ny / norm, nz / norm
            hit = (index % 4, HIT_F32.pack(
                1 + (index % 4094), x, y, z, nx, ny, nz,
                rng.randrange(1024), rng.randrange(64),
                rng.randrange(16), rng.randrange(16), index % 3))
        out.append((1 + (index // run) % 64, rng.getrandbits(64), *clock, hit))
    return out


def _verify_compact(events, key, name_to_id=None, id_to_name=None):
    """Verify full semantic round-trip against the original unquantized events & 72 B flat baseline."""
    flat = _flat(events, key)
    if name_to_id is None:
        name_to_id = {}
        id_to_name = []
        for e in events:
            if e[1] not in name_to_id:
                name_to_id[e[1]] = len(id_to_name)
                id_to_name.append(e[1])
    slab, active = _encode_compact(events, key, name_to_id)
    if active == len(flat):
        assert slab == flat  # the published fallback, not a second estimate
    reconstructed = _read_compact(slab, key, len(events), id_to_name)
    assert len(reconstructed) == len(events)
    for orig, rec in zip(events, reconstructed):
        # Exact 64-bit name, exact actor, exact 64-bit (local, move) clocks.
        assert rec[:4] == orig[:4]
        if orig[4] is None:
            assert rec[4] is None
        else:
            otag, opay = orig[4]
            rtag, rpay = rec[4]
            assert rtag == otag
            ot, ox, oy, oz, onx, ony, onz, odmg, opoise, ostop, obox, ow = HIT_F32.unpack(opay)
            rt, rx, ry, rz, rnx, rny, rnz, rdmg, rpoise, rstop, rbox, rw = HIT_F32.unpack(rpay)
            assert (rt, rdmg, rpoise, rstop, rbox, rw) == (ot, odmg, opoise, ostop, obox, ow)
            assert abs(rx - ox) <= 0.011 and abs(ry - oy) <= 0.011 and abs(rz - oz) <= 0.011
            assert rnx * onx + rny * ony + rnz * onz >= 0.96
    assert active <= len(flat)
    return len(flat), active


def _events(rng, count, run, hit_period):
    out = []
    for index in range(count):
        if index % run == 0:
            clock = rng.getrandbits(64), rng.getrandbits(64)
        hit = None
        if hit_period and index % hit_period == 0:
            # Preserve -0, a subnormal and arbitrary coordinate bits verbatim.
            values = [0x80000000, 1] + [rng.getrandbits(32) for _ in range(4)]
            hit = index % 4, HIT.pack(0xFFFFFFFF, *values, 0xFFFFFFFF, index,
                                      65535, 255, index % 3)
        out.append((1 + (index // run) % 64, rng.getrandbits(64), *clock, hit))
    return out


def _reject(fn, *args):
    try:
        fn(*args)
    except ValueError:
        return
    raise AssertionError("invalid page accepted")


def _verify(events, key):
    flat = _flat(events, key)
    page, active = _encode(events, key)
    actual = _read(page, key, len(events))
    assert actual == events and _flat(actual, key) == flat
    assert active <= len(flat) <= CAPACITY
    return len(flat), active


def _delivery(rng):
    """Corrections replace private pages. Empty receipts still cost one tick."""
    pages, expected = {}, []
    for tick in range(1, 10):
        key = (1, 7, tick, 0)
        events = _events(rng, 0 if tick == 4 else 17, 3, 2)
        if tick >= 6:
            pages[tick] = _encode(_events(rng, 32, 1, 1), key)[0]
        pages[tick] = _encode(events, key)[0]
        expected.extend((tick, seq, e) for seq, e in enumerate(events))
    cursor, released = 0, []
    for confirmed, blocked, expected_cursor in (
        (0, None, 0), (8, None, 4), (8, 6, 5), (8, None, 8), (8, None, 8), (9, None, 9)
    ):
        for tick in range(cursor + 1, min(confirmed, cursor + 4) + 1):
            if tick == blocked:
                break
            rows = _read(pages[tick], (1, 7, tick, 0), 0 if tick == 4 else 17)
            released.extend((tick, seq, e) for seq, e in enumerate(rows))
            cursor = tick
        assert cursor == expected_cursor
    assert released == expected


def _selection(rng):
    """Every index agrees with M6 find_row at line 77, including a side row over a weight row."""
    def oracle(rows, name, weight, side):
        found = [(s is not None, w is not None, i) for i, (n, w, s) in enumerate(rows)
                 if n == name and w in (None, weight) and s in (None, side)]
        return max(found)[2] if found else None
    selectors = [(w, s) for w in (0, 1, 2, None) for s in (None, OURS, THEIRS)]
    for _ in range(64):
        rows = [(name, w, s) for name in range(4) for w, s in selectors if rng.randrange(3) == 0]
        rng.shuffle(rows)
        rows = tuple(rows)
        generation = object()
        table, interned = Routes(generation, rows), InternedRoutes(generation, rows)
        for name in range(5):
            for w, s in selectors:
                want = oracle(rows, name, w, s)
                assert find_once(rows, name, w, s)[0] == want
                assert table.find(generation, name, w, s)[0] == want
                assert interned.resolve(generation, interned.intern(name), w, s) == (want, 0)
    side_wins = ((7, 2, None), (7, None, OURS), (7, None, None))
    assert find_once(side_wins, 7, 2, OURS) == (1, 3) and find_once(side_wins, 7, 2, THEIRS) == (0, 3)
    for bad in (((7, 0),), ((7, 0, 0),), ((7, 0, 3),), ((7, 0, True),), ((7, 0, OURS),) * 2):
        _reject(Routes, object(), bad)
        _reject(InternedRoutes, object(), bad)


def _hostile_pages(far):
    """Flip every bit of a page with one overflow hit. Refuse it, or encode the same page again."""
    key, names = (1, 2, 99, 0), (0xCAFEBABE, 0xF00D)
    ids = {name: i for i, name in enumerate(names)}
    events = [far, (8, 0xF00D, far[2] + 5, far[3] + 3, None), (9, 0xF00D, far[2] + 5, far[3] + 3, None)]
    page, active = _encode_compact(events, key, ids)
    assert page[HEADER.size - 1] == 2 and active < HEADER.size + 3 * FLAT.size
    assert _read_compact(page, key, 3, names) == events
    accepted = 0
    for offset in range(len(page)):
        for bit in range(8):
            bad = bytearray(page)
            bad[offset] ^= 1 << bit
            try:
                decoded = _read_compact(bad, key, 3, names)
            except ValueError:
                continue
            assert _encode_compact(decoded, key, ids)[0] == bad
            accepted += 1
    assert accepted  # An actor or a coordinate can hold another valid value.
    for size in (0, HEADER.size - 1, COMPACT_CAPACITY, len(page) - 1):
        _reject(_read_compact, page[:size], key, 3, names)
    _reject(_read_compact, page + bytes([0xCD]), key, 3, names)
    _reject(_read_compact, page + bytes(1000), key, 3, names)
    _reject(_read_compact, len(page), key, 3, names)  # not a buffer
    hit = COMPACT_HITS + 3
    for offset, raw in ((hit - 1, b"\4"), (hit, bytes(4)), (hit + 39, b"\3"),
                        (hit + 4, b"\0\0\xc0\x7f"), (hit + 24, b"\0\0\x80\xff")):
        bad = bytearray(page)
        bad[offset:offset + len(raw)] = raw
        _reject(_read_compact, bad, key, 3, names)
    # The writer has the same limits in both forms, so it cannot publish a page that the reader
    # refuses. The clock of `late` is beyond the u32 delta, so its page is flat.
    target, *fields = HIT_F32.unpack(far[4][1])
    late = (*far[:2], far[2] + (1 << 33), *far[3:])
    bad_rows = [(*far[:4], bad) for bad in (
        (4, far[4][1]), (0, far[4][1][:20]), (0, HIT_F32.pack(0, *fields)),
        (0, HIT_F32.pack(target, float("nan"), *fields[1:])),
        (0, HIT_F32.pack(target, *fields[:3], float("inf"), *fields[4:])),
        (0, HIT_F32.pack(target, *fields[:-1], 3)))]
    bad_rows += [(actor, *far[1:]) for actor in (0, 65536)] + [(7, 0xBAD, *far[2:])]
    for bad in bad_rows:
        for rows in ([far, bad], [far, late, bad], [late, bad, far]):
            _reject(_encode_compact, rows, key, ids)
        # The reader refuses the same rows in a flat page, which `_flat` packs without checks.
        if len(bad[4][1]) == HIT.size:
            for rows in ([bad], [far, late, bad]):
                _reject(_read_compact, _flat(rows, key), key, len(rows), names)
    for rows in ([far], [far, late, far], [(65535, *far[1:])]):
        page, active = _encode_compact(rows, key, ids)
        assert active == len(page) and page == _flat(rows, key)
        assert _read_compact(page, key, len(rows), names) == rows
    # A flat page is refused when the writer publishes the same rows in the compact form.
    for rows in ([far] * 2, [events[1]] * 50):
        assert len(_encode_compact(rows, key, ids)[0]) != len(_flat(rows, key))
        _reject(_read_compact, _flat(rows, key), key, len(rows), names)
    # A 10 B hit has no normal code -16, no target 0 and no weight 3.
    near = [(*far[:4], (1, HIT_F32.pack(7, 1.5, 2.0, 3.0, 0.0, 1.0, 0.0, 1, 1, 1, 1, 1)))] * 2
    page, active = _encode_compact(near, key, ids)
    assert active == COMPACT_HDR_SIZE + 2 * (COMPACT_ROW.size + COMPACT_HIT_SIZE) + COMPACT_CLOCK.size
    assert len(_read_compact(page, key, 2, names)) == 2
    word = int.from_bytes(page[COMPACT_HITS:COMPACT_HITS + COMPACT_HIT_SIZE], "little")
    for shift, width, value in ((42, 5, 16), (47, 5, 16), (0, 12, 0), (76, 2, 3)):
        bad = bytearray(page)
        changed = word & ~(((1 << width) - 1) << shift) | value << shift
        bad[COMPACT_HITS:COMPACT_HITS + COMPACT_HIT_SIZE] = changed.to_bytes(COMPACT_HIT_SIZE, "little")
        _reject(_read_compact, bad, key, 2, names)
    # A zero normal has no octahedral code and takes the 43 B record.
    level = [(*far[:4], (1, HIT_F32.pack(7, 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1, 1, 1, 1, 1)))] * 2
    page, active = _encode_compact(level, key, ids)
    assert active == 154 and _read_compact(page, key, 2, names) == level
    # The full-size page has the same unused regions.
    events = _events(Random(3), 3, 2, 2)
    page, _ = _encode(events, key)
    assert _read(page, key, 3) == events
    for offset in (HEADER.size + 3 * ROW.size, CLOCKS - 1, CLOCKS + 2 * CLOCK.size, HITS - 1,
                   HITS + 2 * HIT.size, CAPACITY - 1):
        bad = page.copy()
        bad[offset] ^= 1
        _reject(_read, bad, key, 3)


def run():
    assert (HEADER.size, ROW.size, CLOCK.size, HIT.size, FLAT.size, CAPACITY) == (
        32, 16, 16, 40, 72, 13856)
    rng = Random(0xC0E)
    key = (1, 2, 3, 0)
    for size in range(LIMIT + 1):
        events = _events(rng, size, rng.randrange(1, 13), rng.randrange(9))
        if size >= 2:
            events[-1] = events[-2]  # equal values, distinct occurrences
        _verify(events, key)
    _delivery(rng)
    events = _events(rng, LIMIT, 1, 1)
    _verify(events, (1, 2, 3, (1 << 32) - LIMIT))
    # The last two occurrences lie on a second page and keep their sequences.
    second = events[-2:]
    tail_key = (1, 2, 3, LIMIT)
    tail, _ = _encode(second, tail_key)
    assert _read(tail, tail_key, 2) == second
    _reject(_read, tail, key, 2)
    _reject(_read, tail, tail_key, 1)
    _reject(_encode, events + events[:1], key)
    _reject(_encode, events, (1, 2, 3, 0xFFFFFFFE))
    slab, _ = _encode(events, key)
    _reject(_read, slab, (1, 3, 3, 0), LIMIT)
    _reject(_read, slab[:-1], key, LIMIT)
    for offset in (28, 29, 30, 31, 44, 45, 46, 47, HITS + 39):
        bad = slab.copy()
        bad[offset] = 254
        _reject(_read, bad, key, LIMIT)

    # Verify lossless 43 B overflow fallback for far-world coordinates (> 10.24 m) and large damage/target IDs.
    far_hit = (2, HIT_F32.pack(50000, 2500.0, -120.5, 18400.0, 0.0, 1.0, 0.0, 50000, 120, 4, 2, 1))
    far_ev = [(7, 0xCAFEBABE, 1 << 40, 1 << 39, far_hit)]
    # One far hit needs 105 B compact, so the 104 B flat page is published.
    assert _verify_compact(far_ev, (1, 2, 99, 0)) == (104, 104)
    # Two far hits on one clock are smaller compact: 48 + 2 * 6 + 8 + 2 * 43 B.
    assert _verify_compact(far_ev * 2, (1, 2, 99, 0)) == (176, 154)
    # An empty page is the 32 B flat header.
    assert _verify_compact([], (1, 2, 99, 0)) == (32, 32)
    # One page over four canonical ticks, then the last u32 delta and the first beyond it.
    spanning = [e for tick in range(4) for e in _world_events(rng, 8, 1, 0, tick=tick)]
    assert spanning[-1][2] - spanning[0][2] > 3 * SUBTICKS_PER_TICK
    assert _verify_compact(spanning, (1, 2, 99, 0)) == (2336, 496)
    for delta, compact in ((0xFFFFFFFF, True), (1 << 32, False)):
        for field in (2, 3):
            pair = [list(spanning[0]), list(spanning[0])]
            pair[1][field] += delta
            flat_size, active = _verify_compact([tuple(e) for e in pair], (1, 2, 99, 0))
            assert (flat_size, active) == (176, 76 if compact else 176)
    fallback = bytearray(_encode_compact(far_ev, (1, 2, 99, 0), {0xCAFEBABE: 0})[0])
    for offset in (28, 31, HEADER.size + 29, len(fallback) - 1):
        bad = fallback.copy()
        bad[offset] ^= 0xFE
        _reject(_read_compact, bad, (1, 2, 99, 0), 1, (0xCAFEBABE,))
    _reject(_read_compact, fallback[:-1], (1, 2, 99, 0), 1, (0xCAFEBABE,))
    _hostile_pages(far_ev[0])
    _selection(rng)

    metrics = []
    for size, width, period, label in (
        (192, 8, 0, "8 simultaneous cues per clock, no hits"),
        (96, 1, 4, "distinct clocks, 25% hits"),
        (64, 1, 1, "distinct clocks, all hits"),
    ):
        baseline = optimized = 0
        for tick in range(4):
            ev = _world_events(rng, size, width, period, tick=tick)
            _verify(ev, (1, 2, tick, 0))
            a, b = _verify_compact(ev, (1, 2, tick, 0))
            baseline += a
            optimized += b
        metrics.append(dict(name="Cue receipts vs 72 B flat rows", unit="active bytes",
                            fixture=f"4 ticks × {size} cues, {label}, 48 B base-clock header, u32 clock deltas, target-local quantized SoA, 43 B overflow hits, flat fallback",
                            baseline=baseline, optimized=optimized))
    return metrics


if __name__ == "__main__":
    print(run())
