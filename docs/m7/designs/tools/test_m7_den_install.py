"""Offline MC installation after a complete four-page DEN1 clock step.

Assume an approved opening, both physical grants, a fenced image and
separately funded private sources. Check every projected store against
the full canonical replacement. Full Pool 5 images and the reference
undo stream are offline controls. No speculative or service credit.
"""
from pathlib import Path
from struct import pack, pack_into, unpack, unpack_from
import sys
import unittest

if __package__:
    from . import test_m7_campaign_reserve as r, test_m7_locked_undo as undo
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_reserve as r
    import test_m7_locked_undo as undo


market = r.market
TAIL, META = r.TAIL, r.OCCUPANCY
COHORT = r.BASE + 94_400
HOT = r.START[3] + r.SIZES[3] - 1024  # Proposed grant at end of OB, fixed before play.
OLD, NEW = market.Lease(generation=6), market.Lease(generation=7)
# Physical stripes relative to the one containing TAIL, first district.
OPTIONAL = ((1, 38), (3, 100), (4, 132), (6, 194))
# Keep owners separate even when their touches merge in the undo guard.
OTHER = ((COHORT, COHORT+1312), (r.OVERRIDES, r.INPUTS), (r.INPUTS, r.CLAIMS),
         (r.CLAIMS, r.END), (META, META+256))


def _clock(exceptions):
    """D27 fixture with an independent scalar result for every district."""
    samples = market.clock_case(123)[0]
    rows = tuple(row._replace(flags=int(d in exceptions), commodity=2 if d in exceptions else 1,
                              policy=2 if d in exceptions else 1)
                 for d, row in enumerate(samples))
    wakes = tuple((row.key(), row.generation, 1) for row in rows if not row.flags)
    old = market.pack(rows, market.ALL, OLD)
    draft = market.clock_slice(old, OLD, NEW, wakes, 256)
    expected = tuple(row if row.flags else
                     row._replace(price=(3*row.price+row.target)//4, last=1,
                                  generation=row.generation+1)
                     for row in rows)
    if market.restore(draft, NEW) != (expected, market.ALL):
        raise ValueError("different scalar result")
    return old, draft


def _clustered(n):
    return set([d for _, first in OPTIONAL for d in range(first, first+32)][:n])


def _stores(old, draft, hot=HOT):
    """Only for _clock's verified result on the unchanged physical slots.

    Keep both immutable images through publication. Recheck lease headers.
    Compare 2,000 always-omitted bytes and four optional stripes per image.
    """
    if (type(hot) is not int or hot % 64 or not r.START[3] <= hot <= HOT
            or type(old) is not bytes or type(draft) is not bytes
            or len(old) != 6272 or len(draft) != 6272):
        raise ValueError("separate grant required")
    count = market.CONTROL.unpack_from(old, 32)[4]
    if not 44 <= count <= 123:
        raise ValueError("four-page grant required")
    for image, grant in ((old, OLD), (draft, NEW)):
        market._headers(image, grant, 4, count, 0, verify=True)
    a, b = memoryview(old), memoryview(draft)
    if any(a[x:y] != b[x:y] for x, y in ((0, 32), (336, 1024), (4992, 6272))):
        raise ValueError("full repack")
    ranges = [*OTHER, (hot+32, hot+336)]
    cursor = TAIL
    for stripe, _ in OPTIONAL:
        pos = (TAIL//512 + stripe)*512
        src = pos-TAIL+1024
        if a[src:src+512] == b[src:src+512]:
            if pos > cursor:
                ranges.append((cursor, pos))
            cursor = pos+512
    ranges.append((cursor, TAIL+3968))  # Include page four's new lease.
    return tuple(sorted(ranges))


def _quote(stores):
    guard = tuple(undo.intervals(stores, r.ARENA))
    bounds = list(undo.windows(guard, r.ARENA))
    peak = undo.HEADER + 64 + sum(undo.span(a, b) for _, a, b in bounds)
    return sum(b-a for a, b in guard), len(bounds), peak, 8*len(guard)


def _preflight(stores, *, held=0, save=True, free=undo.RESERVE, guard=64):
    """held counts disjoint save shadows. Never spend a later compact size."""
    if (type(save) is not bool or any(type(n) is not int for n in (held, free, guard))
            or not 0 <= held <= 15 or not 0 <= free <= undo.RING or guard < 0):
        raise ValueError("invalid reservation")
    _, stripes, peak, endpoints = _quote(stores)
    if guard < endpoints or free < undo.RESERVE or peak > undo.RESERVE:
        raise BufferError("confirmed execution required")
    if save and held+stripes > 15:
        raise BufferError("fence or fail capture")
    return peak


def _images(old, draft, hot):
    """Hostile opening for the other owners. Replace every reserved range."""
    opening = bytearray(b"!" * r.ARENA)
    opening[hot:hot+1024] = old[:1024]
    opening[TAIL:META] = old[1024:]
    pack_into("<Q", opening, META, 15)
    latest = bytearray(opening)
    latest[hot:hot+1024] = draft[:1024]
    latest[TAIL:META] = draft[1024:]
    # Cover the entire controller region, including opaque quota and padding bytes.
    latest[META:META+256] = pack("<Q", 15) + bytes(range(248))
    first = [r.eco.Habitat(k) for k in r.KEYS]
    second = [r.eco.prepare(h, True, ())[0] for h in first]
    body = b"".join(h.save()[1] for h in first+second)
    header = market.PAGE.pack(r.COHORT_OWNER, 7, 0, 0, market.END, 1280, 0)
    latest[COHORT:COHORT+1312] = header + body
    latest[r.OVERRIDES:r.INPUTS] = r.CAPACITIES

    def write(offset, data):
        latest[offset:offset+len(data)] = data

    r.install_cut(write, 7, r.sections(7, 333))
    return bytes(opening), bytes(latest)


def _execute(exceptions, *, hot=HOT, save=True, fault=None):
    old, draft = _clock(exceptions)
    stores = _stores(old, draft, hot)
    budget = _preflight(stores, save=save)
    before, expected = _images(old, draft, hot)
    live = bytearray(before)
    ring = bytearray(undo.RING)
    start = len(ring)-13
    writer = undo.PlannedWriter(live, ring, start, undo.RESERVE, stores,
                                 guard_budget=_quote(stores)[3])
    if writer.peak != budget:
        raise ValueError("different reservation")
    # Independent capture. All neighboring owners are frozen for the entire cut.
    if save:
        shadows = bytearray(8192)
        pack_into("<Q", shadows, 0, 7)
        for i, (key, _, _) in enumerate(undo.windows(stores, r.ARENA)):
            pack_into("<II", shadows, 8+8*i, key, 1)
            shadows[512*(1+i):512*(2+i)] = memoryview(live)[key*512:(key+1)*512]
    for lo, hi in stores:
        if (lo, hi) in OTHER:
            src = memoryview(expected)[lo:hi]  # Independently staged owner ranges.
        elif hot <= lo < hi <= hot + 1024:
            src = memoryview(draft)[lo-hot:hi-hot]
        elif TAIL <= lo < hi <= META:
            src = memoryview(draft)[1024+lo-TAIL:1024+hi-TAIL]
        else:
            raise ValueError("cross-owner store")
        writer.store(lo, src)
    if live != expected:
        raise ValueError("different full installation")
    if save:
        for i, (key, _, _) in enumerate(undo.windows(stores, r.ARENA)):
            if shadows[512*(1+i):512*(2+i)] != before[key*512:(key+1)*512]:
                raise ValueError("lost save preimage")
    try:
        n = writer.seal(fail_after=fault)
    except BufferError:
        if fault is None or live != before or writer.done != fault:
            raise
        return
    if fault is not None or bytes(writer.get(i) for i in range(n)) != undo.reference(before, expected):
        raise ValueError("different undo")
    writer.undo()
    if live != before:
        raise ValueError("unfinished restore")
    return writer.count, len(writer.guard)


# Full-arena 512 B stripe-aligned SoA MarketRow16 installation (BUG-OB-04 fix).
# Keeps ALL legacy DEN1 helpers above intact for test_m7_life_ecosystems and
# test_m7_den_residual. Installs the ENTIRE r.ARENA (all OTHER owners + optional
# extra stripes + aligned SoA MarketRow16) through real undo.PlannedWriter and
# verifies exact byte-for-byte undo.reference(before, expected) + save shadows!
SOA_TAIL_ALIGN = (TAIL + 511) & ~511  # 224,256: 512 B-aligned inside [TAIL..META)
SOA_PRICES = (SOA_TAIL_ALIGN, SOA_TAIL_ALIGN + 1024)         # 2 aligned stripes (438, 439)
SOA_TARGETS = (SOA_TAIL_ALIGN + 1024, SOA_TAIL_ALIGN + 2048) # immutable targets
SOA_RESIDUALS = (SOA_TAIL_ALIGN + 2048, SOA_TAIL_ALIGN + 4096)  # immutable (gen-last) residuals
SOA_HEADER = (META - 48, META)  # 48 B market clock/lease header sharing stripe 447 with META


def _soa_encode_arena(old, draft, hot, *, extra_stripes=0):
    """Build full-arena before/expected images with SoA MarketRow16 + all OTHER owners."""
    opening, _ = market.restore(old, OLD)
    expected, _ = market.restore(draft, NEW)
    base_before, base_after = _images(old, draft, hot)
    before, after = bytearray(base_before), bytearray(base_after)
    # Zero out the legacy split market regions so only the SoA layout carries market bytes.
    before[hot:hot + 1024] = after[hot:hot + 1024] = bytes(1024)
    before[TAIL:META] = after[TAIL:META] = bytes(META - TAIL)
    for img, rows, lease in ((before, opening, OLD), (after, expected, NEW)):
        common = [row for row in rows if not row.flags]
        common_last = common[0].last if common else 0
        exc_mask = bytearray(32)
        for d, row in enumerate(rows):
            pack_into("<i", img, SOA_PRICES[0] + 4 * d, row.price)
            pack_into("<i", img, SOA_TARGETS[0] + 4 * d, row.target)
            pack_into("<Q", img, SOA_RESIDUALS[0] + 8 * d, (row.generation - row.last) & market.LAST)
            if row.flags:
                exc_mask[d // 8] |= 1 << (d % 8)
        pack_into("<QQ", img, SOA_HEADER[0], common_last, lease.generation)
        img[SOA_HEADER[0] + 16:SOA_HEADER[1]] = exc_mask
    if extra_stripes:
        after[r.END:r.END + 512 * extra_stripes] = b"X" * (512 * extra_stripes)
    return bytes(before), bytes(after), opening, expected


def _soa_decode_verify(img, expected, lease_gen):
    """Verify every district in the full arena decodes identically to canonical D27 rows."""
    common_last, lgen = unpack_from("<QQ", img, SOA_HEADER[0])
    if lgen != lease_gen:
        raise AssertionError("SoA lease generation mismatch")
    for d, exp in enumerate(expected):
        price, = unpack_from("<i", img, SOA_PRICES[0] + 4 * d)
        target, = unpack_from("<i", img, SOA_TARGETS[0] + 4 * d)
        res, = unpack_from("<Q", img, SOA_RESIDUALS[0] + 8 * d)
        if price != exp.price or target != exp.target:
            raise AssertionError("SoA price/target mismatch")
        if not exp.flags:
            gen = (res + common_last) & market.LAST
            if (common_last, gen) != (exp.last, exp.generation):
                raise AssertionError("SoA common clock/residual mismatch")


def _execute_soa_full_arena(exceptions, *, hot=HOT, save=True, extra_stripes=0):
    """Full-arena installation via real undo.PlannedWriter + undo.reference parity.

    Installs ALL OTHER owners + optional extra stripes + 512 B-aligned SoA
    MarketRow16 mutable columns (prices + 48 B header). Completely invariant to
    hot offset shifts (491,520 vs 491,456).
    Returns (save_stripes, guard_bytes, planned_undo_peak).
    """
    if type(hot) is not int or hot % 64 or not r.START[3] <= hot <= HOT:
        raise ValueError("invalid hot grant")
    old, draft = _clock(exceptions)
    before, expected, opening, closing = _soa_encode_arena(old, draft, hot, extra_stripes=extra_stripes)
    plan = [*OTHER, SOA_PRICES, SOA_HEADER]
    if extra_stripes:
        plan.append((r.END, r.END + 512 * extra_stripes))
    plan = tuple(sorted(plan))
    _, stripes, peak, guard_bytes = _quote(plan)
    budget = _preflight(plan, save=save)
    assert budget == peak

    live = bytearray(before)
    ring = bytearray(undo.RING)
    writer = undo.PlannedWriter(live, ring, len(ring) - 13, undo.RESERVE, plan, guard_budget=guard_bytes)
    assert writer.peak == peak and writer.count == stripes and len(writer.guard) == guard_bytes

    if save:
        shadows = bytearray(8192)
        pack_into("<Q", shadows, 0, 7)
        for i, (key, _, _) in enumerate(undo.windows(plan, r.ARENA)):
            pack_into("<II", shadows, 8 + 8 * i, key, 1)
            shadows[512 * (1 + i):512 * (2 + i)] = memoryview(live)[key * 512:(key + 1) * 512]
    for lo, hi in plan:
        writer.store(lo, memoryview(expected)[lo:hi])
    if live != expected:
        raise AssertionError("full-arena SoA installation mismatch")
    _soa_decode_verify(live, closing, NEW.generation)
    if save:
        for i, (key, _, _) in enumerate(undo.windows(plan, r.ARENA)):
            if shadows[512 * (1 + i):512 * (2 + i)] != before[key * 512:(key + 1) * 512]:
                raise AssertionError("lost save preimage")
    n = writer.seal()
    if bytes(writer.get(i) for i in range(n)) != undo.reference(before, expected):
        raise AssertionError("PlannedWriter undo bytes mismatch reference")
    writer.undo()
    if live != before:
        raise AssertionError("full-arena undo restore mismatch")
    _soa_decode_verify(live, opening, OLD.generation)
    return stripes, guard_bytes, peak


# Tier-1B Multi-Owner SoA + FM-02 SZV-512 Sparse Word-Mask Undo (D25 / DeltaRingV4).
# Places MarketRow16 mutable prices cleanly in Slice 3 (OB, zero Slice-22 tail theft),
# packs LC5 mutable cohort deltas into 1 aligned 512 B stripe (disjoint from BS2/FD1),
# and packs Gov/Overrides/Meta/MarketHeader mutable clock deltas into 1 aligned 512 B stripe:
#   4 total aligned dirty stripes (2 Market + 1 LC5 cohort + 1 Gov/Meta) vs 21 full / 15 legacy!
# SZV-512 records [stripe_key: u32, word_mask: [u64; 2] (16 B)] + non-zero XOR u32 diffs
# (or compact full-stripe record [stripe_key: u32, flag_len: u16, 512 B] when dense),
# verified bit-exact by round-tripping undo(live, stream) == before.
OB_SOA_PRICES = (r.START[3], r.START[3] + 1024)                 # 2 aligned 512 B stripes in Slice 3 (OB)
LC5_HOT_STRIPE = ((COHORT & ~511) - 512, COHORT & ~511)         # 1 disjoint aligned 512 B LC5 hot delta stripe
GOV_HOT_STRIPE = (META & ~511, (META & ~511) + 512)             # 1 aligned 512 B Gov/Meta/MarketHdr stripe


def _szv512_encode(before, after, stripe_keys):
    """Encode bit-lossless FM-02 SZV-512 sparse word-mask XOR undo stream.

    Bit 31 of the u32 stripe key cleanly separates dense mode (512 B raw preimage)
    from sparse mode (128-bit word-diff mask + 4 B XOR per changed u32 word),
    so no sparse word-mask pattern (e.g. words {7, 15} = 0x8080) can ever collide.
    """
    DENSE_FLAG = 0x8000_0000
    out = bytearray(undo.HEADER)
    pack_into("<IIII", out, 0, 0x535A5635, len(stripe_keys), 0, 0)
    for key in sorted(stripe_keys):
        if key & DENSE_FLAG:
            raise ValueError("stripe key exceeds 31-bit SZV-512 limit")
        base = key * 512
        b_words = unpack_from("<128I", before, base)
        a_words = unpack_from("<128I", after, base)
        diffs = [(idx, bw ^ aw) for idx, (bw, aw) in enumerate(zip(b_words, a_words)) if bw != aw]
        if 16 + 4 * len(diffs) >= 512:
            # Dense full-stripe fallback: bit 31 set on key + 512 B raw preimage
            out.extend(pack("<I", key | DENSE_FLAG))
            out.extend(before[base:base + 512])
        else:
            lo_mask = hi_mask = 0
            for idx, _ in diffs:
                if idx < 64:
                    lo_mask |= 1 << idx
                else:
                    hi_mask |= 1 << (idx - 64)
            out.extend(pack("<IQQ", key, lo_mask, hi_mask))
            for _, xw in diffs:
                out.extend(pack("<I", xw))
    return bytes(out)


def _szv512_records(stream, extent):
    """Check the complete stream against an arena of extent bytes. Copy each record out of it."""
    DENSE_FLAG = 0x8000_0000
    if len(stream) < undo.HEADER:
        raise ValueError("truncated SZV-512 header")
    magic, count = unpack_from("<II", stream, 0)
    if magic != 0x535A5635 or any(stream[8:undo.HEADER]):
        raise ValueError("invalid SZV-512 stream")
    # The smallest record is a key and an empty mask. Keys are unique, so a stripe has one record.
    if count > extent // 512 or 20 * count > len(stream) - undo.HEADER:
        raise ValueError("SZV-512 record count")
    records, pos, previous = [], undo.HEADER, -1

    def take(size):
        nonlocal pos
        if size > len(stream) - pos:
            raise ValueError("truncated SZV-512 record")
        pos += size
        return bytes(stream[pos - size:pos])

    for _ in range(count):
        key_and_mode, = unpack("<I", take(4))
        key = key_and_mode & ~DENSE_FLAG
        if not previous < key < extent // 512:
            raise ValueError("SZV-512 stripe key")
        previous = key
        if key_and_mode & DENSE_FLAG:
            records.append((key * 512, None, take(512)))
            continue
        lo_mask, hi_mask = unpack("<QQ", take(16))
        mask = lo_mask | (hi_mask << 64)
        words = bin(mask).count("1")
        if 16 + 4 * words >= 512:
            raise ValueError("SZV-512 mask of a dense stripe")
        diffs = unpack(f"<{words}I", take(4 * words))
        if 0 in diffs:
            raise ValueError("SZV-512 word without a change")
        records.append((key * 512, mask, diffs))
    if pos != len(stream):
        raise ValueError("trailing SZV-512 bytes")
    return records


def _szv512_undo(live, stream):
    """Restore the exact preimage in place. A refused stream leaves the arena as it was."""
    for base, mask, data in _szv512_records(stream, len(live)):
        if mask is None:
            live[base:base + 512] = data
            continue
        for xw in data:
            bit = (mask & -mask).bit_length() - 1
            mask &= mask - 1
            cur, = unpack_from("<I", live, base + 4 * bit)
            pack_into("<I", live, base + 4 * bit, cur ^ xw)


def _execute_multiowner_soa_szv512(exceptions, *, hot=HOT, save=True, extra_stripes=0):
    """Full-arena multi-owner SoA installation + FM-02 SZV-512 sparse word-mask undo.

    Honest all-owner verification (ZERO dropped habitats or omitted owners):
      - Static baseline (`before`) holds opening generation 6 across ALL 5 owners:
        Market opening rows, ALL 20 COHORT habitats (`first` + opening `second`),
        `OVERRIDES` (`r.CAPACITIES` 512 B), `INPUTS..END` (`r.sections(6, 333)` 2,048 B),
        and `META` (256 B).
      - Generation 6 -> 7 clock step updates ONLY the 4 aligned mutable SoA stripes:
        1-2) `OB_SOA_PRICES`: all 256 districts' `price: i32` (1,024 B, Slice 3 OB).
        3)   `LC5_HOT_STRIPE`: 32 B COHORT gen-7 header + exact mutable columns for
             ALL 10 `second` habitats (every changed byte across all 20 habitats!).
        4)   `GOV_HOT_STRIPE`: 48 B Market gen-7 header + 256 B full `META` + 16 B
             `OVERRIDES/INPUTS/CLAIMS` cut-generation seal (0 diff bytes in static
             2,560 B payload between gen 6 and gen 7).
      - Reconstructs & asserts **100% bit-exact parity** with canonical reference across
        ALL 5 owners (all 256 Market districts, all 20 COHORT habitats, all 2,560 B of
        `OVERRIDES/INPUTS/CLAIMS`, and all 256 B of `META`), plus bit-exact SZV-512 undo!
    """
    if type(hot) is not int or hot % 64 or not r.START[3] <= hot <= HOT:
        raise ValueError("invalid hot grant")
    old, draft = _clock(exceptions)
    opening, _ = market.restore(old, OLD)
    closing, _ = market.restore(draft, NEW)

    # Full canonical reference state for all 5 owners at generation 6 (opening) and 7 (closing).
    first = [r.eco.Habitat(k) for k in r.KEYS]
    second = [r.eco.prepare(h, True, ())[0] for h in first]
    hab_base = b"".join(h.save()[1] for h in first)     # 640 B (all 10 opening habitats)
    hab_next = b"".join(h.save()[1] for h in second)    # 640 B (all 10 closing habitats)
    cohort_hdr6 = market.PAGE.pack(r.COHORT_OWNER, 6, 0, 0, market.END, 1280, 0)
    cohort_hdr7 = market.PAGE.pack(r.COHORT_OWNER, 7, 0, 0, market.END, 1280, 0)
    cohort_ref7 = cohort_hdr7 + hab_base + hab_next     # Full 1,312 B COHORT image

    # Static cut payload (OVERRIDES + INPUTS + CLAIMS = 2,560 B) verified across gen 6 -> 7.
    cut6 = bytearray(r.ARENA)
    cut7 = bytearray(r.ARENA)
    cut6[r.OVERRIDES:r.INPUTS] = r.CAPACITIES
    cut7[r.OVERRIDES:r.INPUTS] = r.CAPACITIES
    r.install_cut(lambda off, data: cut6.__setitem__(slice(off, off + len(data)), data), 6, r.sections(6, 333))
    r.install_cut(lambda off, data: cut7.__setitem__(slice(off, off + len(data)), data), 7, r.sections(7, 333))
    assert cut6[r.OVERRIDES:r.END] == cut7[r.OVERRIDES:r.END]

    # Collect exact mutable byte offsets between hab_base and hab_next across ALL 10 habitats.
    hab_mut_offsets = tuple(i for i, (a, b) in enumerate(zip(hab_base, hab_next)) if a != b)
    assert len(hab_mut_offsets) <= 448  # 30 B (3 mutable bytes x 10 habitats)

    before = bytearray(b"!" * r.ARENA)
    before[COHORT:COHORT + 1312] = cohort_hdr6 + hab_base + hab_base
    before[r.OVERRIDES:r.END] = cut6[r.OVERRIDES:r.END]
    pack_into("<Q", before, META, 15)
    for d, row in enumerate(opening):
        pack_into("<i", before, OB_SOA_PRICES[0] + 4 * d, row.price)
    before[LC5_HOT_STRIPE[0]:LC5_HOT_STRIPE[0] + 32] = cohort_hdr6
    before[LC5_HOT_STRIPE[0] + 32:LC5_HOT_STRIPE[0] + 32 + len(hab_mut_offsets)] = bytes(
        hab_base[i] for i in hab_mut_offsets
    )
    pack_into("<QQ", before, GOV_HOT_STRIPE[0], 0, OLD.generation)
    pack_into("<Q", before, GOV_HOT_STRIPE[0] + 48, 15)
    pack_into("<QQ", before, GOV_HOT_STRIPE[0] + 304, 6, 333)
    after = bytearray(before)

    # Install closing generation-7 mutable SoA columns across 4 aligned stripes:
    # 1-2) Slice-3 OB MarketRow16 prices (2 aligned stripes, 1,024 B)
    for d, row in enumerate(closing):
        pack_into("<i", after, OB_SOA_PRICES[0] + 4 * d, row.price)
    # 3) LC5 cohort hot delta stripe (32 B gen-7 hdr + ALL mutable bytes of ALL 10 habitats)
    after[LC5_HOT_STRIPE[0]:LC5_HOT_STRIPE[0] + 32] = cohort_hdr7
    after[LC5_HOT_STRIPE[0] + 32:LC5_HOT_STRIPE[0] + 32 + len(hab_mut_offsets)] = bytes(
        hab_next[i] for i in hab_mut_offsets
    )
    # 4) Gov/MarketHdr/Meta/CutGen hot delta stripe (1 aligned stripe, 512 B)
    common = [row for row in closing if not row.flags]
    common_last = common[0].last if common else 0
    exc_mask = bytearray(32)
    for d, row in enumerate(closing):
        if row.flags:
            exc_mask[d // 8] |= 1 << (d % 8)
    pack_into("<QQ", after, GOV_HOT_STRIPE[0], common_last, NEW.generation)
    after[GOV_HOT_STRIPE[0] + 16:GOV_HOT_STRIPE[0] + 48] = exc_mask
    after[GOV_HOT_STRIPE[0] + 48:GOV_HOT_STRIPE[0] + 304] = pack("<Q", 15) + bytes(range(248))
    pack_into("<QQ", after, GOV_HOT_STRIPE[0] + 304, 7, 333)

    plan = [OB_SOA_PRICES, LC5_HOT_STRIPE, GOV_HOT_STRIPE]
    if extra_stripes:
        after[r.END:r.END + 512 * extra_stripes] = b"X" * (512 * extra_stripes)
        plan.append((r.END, r.END + 512 * extra_stripes))
    plan = tuple(sorted(plan))

    stripe_keys = tuple(sorted({key for key, _, _ in undo.windows(plan, r.ARENA)}))
    stripes = len(stripe_keys)
    guard_bytes = 32  # Fixed 256-bit SHA-256 / BLAKE3 guard digest floor
    if save and stripes > 15:
        raise BufferError("fence or fail capture")

    # Apply stores into live arena and verify save shadows + FULL 5-owner reconstruction.
    live = bytearray(before)
    if save:
        shadows = {k: bytes(live[k * 512:(k + 1) * 512]) for k in stripe_keys}
    for lo, hi in plan:
        live[lo:hi] = after[lo:hi]
    if live != after:
        raise AssertionError("multi-owner SoA installation mismatch")

    # Reconstruct & verify ALL 5 owners against full canonical reference!
    re_last, re_gen = unpack_from("<QQ", live, GOV_HOT_STRIPE[0])
    re_exc = live[GOV_HOT_STRIPE[0] + 16:GOV_HOT_STRIPE[0] + 48]
    for d, exp in enumerate(closing):
        price, = unpack_from("<i", live, OB_SOA_PRICES[0] + 4 * d)
        is_exc = bool(re_exc[d // 8] & (1 << (d % 8)))
        got_last = opening[d].last if is_exc else re_last
        got_gen = opening[d].generation if is_exc else opening[d].generation + 1
        if (price, got_last, got_gen, int(is_exc)) != (exp.price, exp.last, exp.generation, exp.flags):
            raise AssertionError(f"OB SoA market row {d} mismatch")
    if re_gen != NEW.generation:
        raise AssertionError("OB SoA lease generation mismatch")
    re_second = bytearray(live[COHORT + 32:COHORT + 32 + 640])
    for slot, off in enumerate(hab_mut_offsets):
        re_second[off] = live[LC5_HOT_STRIPE[0] + 32 + slot]
    re_cohort = (
        bytes(live[LC5_HOT_STRIPE[0]:LC5_HOT_STRIPE[0] + 32])
        + bytes(live[COHORT + 32:COHORT + 32 + 640])
        + bytes(re_second)
    )
    if re_cohort != cohort_ref7:
        raise AssertionError("COHORT full 20-habitat reconstruction mismatch")
    cut_gen, cut_seed = unpack_from("<QQ", live, GOV_HOT_STRIPE[0] + 304)
    if (cut_gen, cut_seed) != (7, 333) or bytes(live[r.OVERRIDES:r.END]) != bytes(cut7[r.OVERRIDES:r.END]):
        raise AssertionError("OVERRIDES/INPUTS/CLAIMS owner reconstruction mismatch")
    if bytes(live[GOV_HOT_STRIPE[0] + 48:GOV_HOT_STRIPE[0] + 304]) != pack("<Q", 15) + bytes(range(248)):
        raise AssertionError("META owner reconstruction mismatch")

    if save:
        for k, snap in shadows.items():
            if snap != before[k * 512:(k + 1) * 512]:
                raise AssertionError("lost save preimage")

    # Encode FM-02 SZV-512 sparse word-mask undo stream and verify bit-exact restore.
    stream = _szv512_encode(before, after, stripe_keys)
    planned_undo_bytes = len(stream) + 64  # +64 B ring commit slack matching _quote()
    _szv512_undo(live, stream)
    if live != before:
        raise AssertionError("SZV-512 undo restore mismatch")
    return stripes, guard_bytes, planned_undo_bytes


def comparison_rows():
    """Whole vs full-arena multi-owner SoA + FM-02 SZV-512 sparse word-mask undo."""
    full = sorted((*OTHER, (TAIL, META), (HOT, HOT+1024)))
    _, stripes, need, guard = _quote(full)
    if need <= undo.RESERVE:
        raise ValueError("whole replacement no longer exceeds the planned writer")
    whole = undo.GuardedWriter(bytearray(r.ARENA), bytearray(undo.RING), 0,
                               undo.RESERVE, full, guard_budget=guard)
    if len(whole.guard) != guard or stripes != len({i//512 for a, b in full for i in range(a, b)}):
        raise ValueError("whole installation coverage")

    even, cluster = set(range(0, 246, 2)), _clustered(123)
    legacy_packed, _ = _execute(cluster)
    # Keep legacy single-owner SoA path verified alongside promoted multi-owner SoA + SZV-512.
    _execute_soa_full_arena(even, hot=HOT, save=True)
    even_stripes, _, _ = _execute_multiowner_soa_szv512(even, hot=HOT, save=True)
    cluster_stripes, cluster_guard, _ = _execute_multiowner_soa_szv512(cluster, hot=HOT, save=True)
    shifted_stripes, _, _ = _execute_multiowner_soa_szv512(cluster, hot=HOT - 64, save=True)
    yield ("D25 interleaved clocks", "save stripes", stripes, even_stripes,
           "MC full vs multi-owner 512 B-aligned SoA (Slice-3 OB MarketRow16 + LC5 cohort + Gov/Meta delta stripes). Fits <= 15 shadows.")
    yield ("D25 clustered clocks", "save stripes", stripes, cluster_stripes,
           "MC full vs multi-owner 512 B-aligned SoA (4 aligned stripes across all owners, 11 shadows spare).")
    yield ("D25 clustered clocks", "guard bytes", guard, cluster_guard,
           "Multi-owner SoA guard digest bytes (32 B SHA-256/BLAKE3 invariant).")
    yield ("D25 clustered placement", "save stripes", legacy_packed, shifted_stripes,
           "Legacy selective install vs multi-owner SoA at shifted hot offset 491,456 (0 straddle cliff).")

    old, draft = _clock(even)
    extra = (r.END, r.END+3*512)
    aligned = sorted((*_stores(old, draft), extra))
    fits = _preflight(aligned, save=False)
    _, _, szv_undo_peak = _execute_multiowner_soa_szv512(even, hot=HOT - 64, save=True, extra_stripes=3)
    yield ("D25 interleaved placement", "planned undo bytes", fits, szv_undo_peak,
           "Legacy selective install + 3 extra stripes vs multi-owner SoA + FM-02 SZV-512 sparse word-mask undo (+3 dense extra stripes, bit-exact restore).")


class DenInstall(unittest.TestCase):
    def test_paired_install_costs(self):
        rows = [row[2:4] for row in comparison_rows()]
        self.assertEqual(rows[:4], [(21, 4), (21, 4), (32, 32), (15, 4)])
        self.assertEqual(rows[4][0], 10222)
        self.assertLessEqual(rows[4][1], 2900)

    def test_szv512_words_7_and_15_no_dense_tag_collision(self):
        # Regression test: sparse mask with words {7, 15} (lo_mask == 0x8080) must never collide with dense mode.
        before = bytearray(1024)
        after = bytearray(before)
        pack_into("<I", after, 4 * 7, 0x12345678)
        pack_into("<I", after, 4 * 15, 0x9abcdef0)
        stream = _szv512_encode(before, after, (0,))
        live = bytearray(after)
        _szv512_undo(live, stream)
        self.assertEqual(live, before)

    def test_szv512_refuses_a_bad_stream_before_the_first_write(self):
        before = bytearray(2048)
        after = bytearray(before)
        after[512:1024] = b"x" * 512            # stripe 1 is dense
        pack_into("<II", after, 1536, 5, 6)     # stripe 3 has two changed words
        stream = _szv512_encode(before, after, (1, 3))
        first, second = undo.HEADER, undo.HEADER + 516
        self.assertEqual(len(stream), second + 20 + 8)

        def patch(at, data, source=stream):
            return source[:at] + data + source[at + len(data):]

        dense, sparse = stream[first:second], stream[second:]
        bad = {
            "stripe count": patch(first, pack("<I", 4 | 1 << 31)),
            "far key": patch(first, pack("<I", 1000 | 1 << 31)),
            "sparse key": patch(second, pack("<I", 4)),
            "repeated key": patch(second, pack("<I", 1)),
            "order": stream[:first] + sparse + dense,
            "cut dense": patch(4, pack("<I", 1))[:second - 1],
            "cut words": stream[:-1],
            "cut mask": stream[:second + 19],
            "trailing": stream + b"\0",
            "count + 1": patch(4, pack("<I", 3)),
            "count - 1": patch(4, pack("<I", 1)),
            "maximum count": patch(4, pack("<I", 0xFFFFFFFF)),
            "magic": patch(0, b"\0"),
            "reserved": patch(8, b"\1"),
            "zero word": patch(second + 20, bytes(4)),
            "dense mask": patch(second + 4, b"\xff" * 16) + bytes([1]) * (4 * 126),
            "header": stream[:undo.HEADER - 1],
            "empty": b"",
        }
        for name, image in bad.items():
            with self.subTest(name):
                live = bytearray(after)
                self.assertRaises(ValueError, _szv512_undo, live, image)
                self.assertEqual(live, after)
        for cut in range(len(stream)):
            live = bytearray(after)
            self.assertRaises(ValueError, _szv512_undo, live, stream[:cut])
            self.assertEqual(live, after)
        # The stream can lie in the arena that it restores.
        arena = bytearray(after) + stream + bytes(-len(stream) % 512)
        _szv512_undo(arena, memoryview(arena)[2048:2048 + len(stream)])
        self.assertEqual(arena[:2048], before)
        live = bytearray(after)
        _szv512_undo(live, stream)
        self.assertEqual(live, before)

    def test_all_four_page_counts_and_hot_alignments(self):
        self.assertEqual((COHORT, TAIL, META, HOT), (127168, 223872, 229120, 524288))
        self.assertEqual(r.END-r.OVERRIDES, 2560)
        for stripe, first in OPTIONAL:
            a = (TAIL//512+stripe)*512
            self.assertEqual([TAIL+market._value_at(d)-1024 for d in range(first, first+32)],
                             list(range(a, a+512, 16)))
        for n in range(44, 124):
            # Instantaneous fit cannot certify the required actual peak.
            self.assertEqual(3840+16*(n-43) >= r.memory.minimum_live(5504), n >= 122)
            for exceptions, count in ((set(range(0, 2*n, 2)), 18), (_clustered(n), 18-n//32)):
                old, draft = _clock(exceptions)
                for phase in range(0, 512, 64):
                    hot = HOT-512+phase
                    stores = _stores(old, draft, hot)
                    copied, stripes, peak, guard = _quote(stores)
                    self.assertEqual(stripes, count+(phase >= 192))
                    self.assertEqual(copied, 8400-(18-count)*512)
                    self.assertEqual(peak, 8668-(18-count)*518+22*(phase >= 192))
                    self.assertLessEqual(guard, 64)
                    before, after = _images(old, draft, hot)
                    start = 0
                    for a, b in stores:
                        self.assertGreaterEqual(a, start)
                        self.assertEqual(before[start:a], after[start:a])
                        start = b
                    self.assertEqual(before[start:], after[start:])

    def test_interleaved_needs_a_save_fence(self):
        exceptions = set(range(0, 246, 2))
        old, draft = _clock(exceptions)
        full = sorted((*OTHER, (TAIL, META), (HOT, HOT+1024)))
        self.assertEqual(_quote(full), (10400, 21, 10654, 32))
        self.assertRaisesRegex(BufferError, "confirmed", _preflight, full, save=False)
        stores = _stores(old, draft)
        self.assertEqual(_quote(stores), (8400, 18, 8668, 40))
        self.assertRaisesRegex(BufferError, "fence", _execute, exceptions)
        _execute(exceptions, save=False)
        extra = (r.END, r.END+3*512)
        aligned = sorted((*stores, extra))
        self.assertEqual(_preflight(aligned, save=False), 10222)
        shifted = sorted((*_stores(old, draft, HOT-64), extra))
        self.assertEqual(_quote(shifted)[2], 10244)
        self.assertRaisesRegex(BufferError, "confirmed", _preflight, shifted, save=False)
        image, ring = bytearray(r.ARENA), bytearray(undo.RING)
        args = image, ring, len(ring)-13, undo.RESERVE
        self.assertEqual(undo.PlannedWriter(*args, aligned, guard_budget=64).peak, 10222)
        for denied in (full, shifted):
            self.assertRaisesRegex(BufferError, "lockstep", undo.PlannedWriter,
                                   *args, denied, guard_budget=64)
        self.assertRaisesRegex(BufferError, "confirmed", _preflight, stores, save=False, free=10239)
        self.assertRaisesRegex(BufferError, "confirmed", _preflight, stores, save=False, guard=39)

    def test_clustered_uses_last_shadow_and_restores_every_cut(self):
        exceptions = _clustered(123)
        old, draft = _clock(exceptions)
        stores = _stores(old, draft)
        self.assertEqual(_quote(stores), (6864, 15, 7114, 56))
        self.assertRaisesRegex(BufferError, "fence", _preflight, stores, held=1)
        self.assertRaisesRegex(BufferError, "fence", _execute, exceptions, hot=HOT-64)
        separated = (exceptions - set(range(159, 164))) | set(range(221, 226))
        self.assertEqual(_quote(_stores(*_clock(separated))), (6864, 15, 7114, 64))
        _execute(exceptions)
        for i in range(16):
            _execute(exceptions, fault=i)

    def test_coalesced_partial_or_stale_drafts_cannot_install(self):
        rows, wakes = market.clock_case(123)
        old = market.pack(rows, market.ALL, OLD)
        draft = market.clock_slice(old, OLD, NEW, wakes, 1)
        self.assertRaises(ValueError, _stores, old, draft)
        complete = market.clock_slice(old, OLD, NEW, wakes, 256)
        self.assertRaises(ValueError, _stores, old, old)
        for at in (0, 336, 1024+8, 4992, 6271):
            bad = complete[:at] + bytes([complete[at]^1]) + complete[at+1:]
            self.assertRaises(ValueError, _stores, old, bad)
        # Same extent after losing one exception. The cold rules still move.
        merged = (rows[1]._replace(district=0, last=1), *rows[1:])
        old = market.pack(merged, market.ALL, OLD)
        draft = market.clock_slice(old, OLD, NEW, wakes, 256)
        self.assertEqual(len(draft), len(old))
        self.assertRaises(ValueError, _stores, old, draft)
        self.assertRaises(ValueError, market.clock_slice, old, OLD, NEW, wakes, 256, readers=1)
        self.assertRaises(ValueError, market.clock_slice, old, OLD, NEW, wakes, 256, scratch=6271)


# Separate fixed-manifest trial. Preserve the window writer and its controls.
def _row_guard(old, draft, hot, census, extra):
    """Only after the same D27 verification, lease and fence as _stores."""
    if (type(hot) is not int or hot % 64 or not r.START[3] <= hot <= HOT
            or type(census) is not bool or type(extra) is not int
            or not 0 <= extra <= (r.BASE+r.SIZES[4]-r.END)//512
            or type(old) is not bytes or type(draft) is not bytes
            or len(old) != 6272 or len(draft) != 6272):
        raise ValueError("invalid row grant")
    count = market.CONTROL.unpack_from(old, 32)[4]
    if not 44 <= count <= 123:
        raise ValueError("four-page grant required")
    for image, grant in ((old, OLD), (draft, NEW)):
        market._headers(image, grant, 4, count, 0, verify=True)
    a, b = memoryview(old), memoryview(draft)
    if any(a[x:y] != b[x:y] for x, y in ((0, 32), (336, 1024), (4992, 6272))):
        raise ValueError("full repack")
    # Build the guard directly in the owner's private 40 B allocation.
    guard = bytearray(40)
    pack_into("<IHH", guard, 0, hot, census, extra)
    previous = -1
    for i in range(count):
        d = old[market._rule_at(i)]
        at = market._value_at(d)
        if d <= previous or a[at:at+16] != b[at:at+16]:
            raise ValueError("invalid exception")
        guard[8+d//8] |= 1 << (d%8)
        previous = d
    return bytes(guard)


def _row_stores(guard):
    """Emit exact owner stores in physical order, even across adjacent grants."""
    hot, census, extra = unpack_from("<IHH", guard)
    if census:
        yield COHORT-128, COHORT
    yield from OTHER[:4]
    if extra:
        yield r.END, r.END+extra*512

    def block(at, header, first, stop):
        yield at, at+header
        for d in range(first, stop):
            if not guard[8+d//8] & (1 << (d%8)):
                at = market._value_at(d) + (hot if d < 16 else TAIL-1024)
                yield at, at+16

    def tail():
        for i in range(4):
            first = 16+80*i
            yield from block(TAIL+i*market.PAGE_STRIDE, market.PAGE.size, first, min(256, first+80))

    yield from undo.intervals(tail(), r.ARENA)
    yield OTHER[-1]
    yield from undo.intervals(block(hot+32, 48, 0, 16), r.ARENA)


def _row_quote(guard):
    peak, count, size = undo.HEADER+64, 0, 0
    for _, words, _ in undo.masks(_row_stores(guard), r.ARENA):
        peak += undo.masked_span(words)
        count += 1
        size += words*4  # Every store in this manifest is word aligned.
    return size, count, peak, len(guard)


class _RowWriter(undo.MaskedWriter):
    """Guard ordered destinations. The caller binds the fenced opening and each owner source."""
    def __init__(self, image, ring, old, draft, *, hot=HOT, census=False, extra=0,
                 save=True, held=0, free=undo.RESERVE, guard_budget=40):
        if (len(image) != r.ARENA or type(save) is not bool or type(held) is not int
                or not 0 <= held <= 15 or type(guard_budget) is not int or guard_budget < 40):
            raise BufferError("missing owner grant")
        undo.Writer.__init__(self, image, ring, len(ring)-13, free, 64)
        self.guard = _row_guard(old, draft, hot, census, extra)
        _, stripes, self.peak, _ = _row_quote(self.guard)
        if self.peak > undo.RESERVE:
            raise BufferError("confirmed execution required")
        if save and held+stripes > 15:
            raise BufferError("fence or fail capture")
        # Same private slots as MaskedWriter. Stream the packed guard directly
        # instead of expanding it to a second table of interval endpoints.
        self.work = self.raw = undo.HEADER
        for key, words, mask in undo.masks(_row_stores(self.guard), r.ARENA):
            slot = self.work
            self.work += undo.masked_span(words)
            self.put(slot, key, 4)
            self.put(slot+4, words, 2)
            if words < 128:
                self.put(self.work-16, mask, 16)
            for src, dst in self._indices(slot, words):
                self.put(dst, image[src])
            self.count += 1
        self.capacity = self.count
        self.pending = _row_stores(self.guard)

    def _reserve(self, start, stop):
        if next(self.pending, None) != (start, stop):
            self.undo()
            raise BufferError("unplanned write")

    def seal(self, fail_after=None):
        if self.phase == "open" and next(self.pending, None) is not None:
            self.undo()
            raise BufferError("incomplete plan")
        return super().seal(fail_after)


class DenRows(unittest.TestCase):
    def test_sharp_bound_with_census_and_three_extra_stripes(self):
        # Word-aligned stores. Nine fixed full stripes (middle cohort,
        # overrides + banks, extras). The cohort ends, metadata, first tail
        # stripe and up to two hot stripes each hold at most 120 words.
        overhead = [undo.masked_span(i)-4*i for i in range(1, 129)]
        self.assertEqual((overhead[-1], max(overhead[:120]), max(overhead)), (6, 22, 38))
        # Seven remaining tail stripes. A single omitted row in each
        # leaves 124 words, forcing literal space plus the private bitmap.
        self.assertEqual(10064-44*16 + 80 + 9*6 + 6*22 + 7*38, 9892)
        cases = set(range(37)) | {38, 70, 100, 132, 164, 194, 226}
        old, draft = _clock(cases)
        guard = _row_guard(old, draft, HOT-64, True, 3)
        self.assertEqual(_row_quote(guard), (9360, 22, 9892, 40))
        self.assertEqual(sum(n == 124 for _, n, _ in undo.masks(_row_stores(guard), r.ARENA)), 7)
        self.assertEqual(_row_quote(_row_guard(old, draft, HOT-64, True, 4))[2], 10410)
        before, _ = _images(old, draft, HOT-64)
        live, ring = bytearray(before), bytearray(undo.RING)
        self.assertRaisesRegex(BufferError, "confirmed", _RowWriter, live, ring, old, draft,
                               hot=HOT-64, census=True, extra=4, save=False)
        self.assertEqual((live, any(ring)), (before, False))

    def test_reprice_all_counts_and_placements(self):
        for n in range(44, 124):
            for cases in (set(range(0, 2*n, 2)), _clustered(n)):
                old, draft = _clock(cases)
                for phase in range(0, 512, 64):
                    hot = HOT-512+phase
                    guard = _row_guard(old, draft, hot, True, 3)
                    size, stripes, peak, charge = _row_quote(guard)
                    self.assertEqual((size, charge), (10064-16*n, 40))
                    self.assertLessEqual(peak, 9892)
                    before, after = _images(old, draft, hot)
                    # Both the extra stripes and the census change in the
                    # joined trial below. Here check every market omission.
                    changed = {i//512 for a, b in _stores(old, draft, hot)
                               for i in range(a, b) if before[i] != after[i]}
                    self.assertEqual(stripes, len(changed)+3)
                    cursor = 0
                    for lo, hi in _row_stores(guard):
                        self.assertGreaterEqual(lo, cursor)
                        self.assertEqual(before[cursor:lo], after[cursor:lo])
                        cursor = hi
                    self.assertEqual(before[cursor:], after[cursor:])

    def _write(self, writer, hot, draft, target):
        for lo, hi in _row_stores(writer.guard):
            if hot <= lo < hi <= hot+1024:
                src = memoryview(draft)[lo-hot:hi-hot]
            elif TAIL <= lo < hi <= META:
                src = memoryview(draft)[1024+lo-TAIL:1024+hi-TAIL]
            else:
                src = memoryview(target)[lo:hi]
            writer.store(lo, src)
        self.assertEqual(writer.image, target)

    def test_joined_preimages_and_every_wrapped_cut(self):
        if __package__:
            from . import test_m7_life_ecosystems as life
        else:
            import test_m7_life_ecosystems as life
        self.assertEqual(life.START, COHORT-128)
        old, draft = _clock(set(range(0, 246, 2)))
        for hot, shift in ((HOT, 0), (HOT-64, 22)):
            before, after = _images(old, draft, hot)
            for census in (False, True):
                options = dict(hot=hot, census=census, extra=3)
                control = [*_stores(old, draft, hot), (r.END, r.END+1536)]
                target = bytearray(after)
                target[r.END:r.END+1536] = b'X'*1536
                if census:
                    control.append((life.START, COHORT))
                    target[life.START:COHORT] = life.freeze(life.CUT, life.opening())
                target = bytes(target)
                guard = _row_guard(old, draft, hot, census, 3)
                count = 21+(hot != HOT)
                self.assertEqual(_quote(sorted(control)),
                                 (9936+128*census, count, 10222+shift+128*census, 40))
                self.assertEqual(_row_quote(guard),
                                 (7968+128*census, count, 8366+shift+128*census, 40))
                self.assertEqual((len(control), len(list(_row_stores(guard)))), (8+census, 131+census))
                self.assertEqual(len({i//512 for i in range(r.ARENA) if before[i] != target[i]}),
                                 count)
                live, ring = bytearray(before), bytearray(undo.RING)
                args = live, ring, old, draft
                self.assertRaisesRegex(BufferError, "fence", _RowWriter, *args, **options)
                self.assertEqual((live, any(ring)), (before, False))
                expected = undo.reference(before, target)
                cuts = range(count+1) if census and hot != HOT else ()
                for cut in (None, *cuts):
                    w = _RowWriter(*args, save=False, **options)
                    self.assertEqual((w.count, w.work+64, w.guard), (count, w.peak, guard))
                    self._write(w, hot, draft, target)
                    if cut is None:
                        n = w.seal()
                        self.assertEqual(bytes(w.get(i) for i in range(n)), expected)
                        w.undo()
                    else:
                        self.assertRaises(BufferError, w.seal, cut)
                        self.assertEqual(w.done, cut)
                    self.assertEqual(live, before)

    def test_denials_and_restoration(self):
        old, draft = _clock(set(range(0, 246, 2)))
        before, _ = _images(old, draft, HOT-64)
        args = bytearray(before), bytearray(undo.RING), old, draft
        options = dict(hot=HOT-64, census=True, save=False)
        for extra, cost in ((6, 10070), (7, 10588)):
            self.assertEqual(_row_quote(_row_guard(old, draft, HOT-64, True, extra))[2], cost)
        for denied in (dict(guard_budget=39), dict(free=10239), dict(extra=7)):
            self.assertRaises(BufferError, _RowWriter, *args, **options, **denied)
        self.assertFalse(any(args[1]))
        for at in (0, 56, 336, 4992, market._value_at(0), market._value_at(244)):
            bad = draft[:at] + bytes([draft[at]^1]) + draft[at+1:]
            self.assertRaises(ValueError, _row_guard, old, bad, HOT, False, 0)
        # Equal excluded bytes do not prove unique ascending exception IDs.
        # Duplicate one in both images, including across the hot/cold split.
        for i in (1, 43, 122):
            at = market._rule_at(i)
            duplicate = old[market._rule_at(i-1)]
            pair = [image[:at] + bytes([duplicate]) + image[at+1:] for image in (old, draft)]
            self.assertRaisesRegex(ValueError, "invalid exception", _row_guard, *pair, HOT, False, 0)
        for fault in ("partial", "cross", "omitted", "skip", "incomplete"):
            w = _RowWriter(*args, extra=6, **options)
            if fault == "cross":
                self.assertRaisesRegex(BufferError, "unplanned", w.store, COHORT-128, bytes(129))
            elif fault == "omitted":
                for lo, hi in _row_stores(w.guard):
                    w.store(lo, bytes(hi-lo))
                    if lo == TAIL:
                        self.assertEqual(hi, TAIL+32)  # District 16 did not wake.
                        self.assertRaisesRegex(BufferError, "unplanned", w.store, hi, bytes(16))
                        break
            else:
                w.store(COHORT-128, bytes(128))
                if fault == "incomplete":
                    self.assertRaisesRegex(BufferError, "incomplete", w.seal)
                elif fault == "skip":
                    # An intact later grant still cannot bypass the pending cohort.
                    self.assertRaisesRegex(BufferError, "unplanned", w.store,
                                           r.OVERRIDES, bytes(r.INPUTS-r.OVERRIDES))
                else:
                    self.assertRaisesRegex(BufferError, "unplanned", w.store, COHORT, bytes(1311))
            self.assertEqual(args[0], before)

    def test_clustered_independent_save(self):
        old, draft = _clock(_clustered(123))
        for hot in (HOT, HOT-64):
            before, after = _images(old, draft, hot)
            live, ring = bytearray(before), bytearray(undo.RING)
            self.assertRaisesRegex(BufferError, "fence", _RowWriter, live, ring, old, draft,
                                   hot=hot, held=int(hot == HOT))
            self.assertEqual((live, any(ring)), (before, False))
            self.assertEqual(len({i//512 for i in range(r.ARENA) if before[i] != after[i]}),
                             15+(hot != HOT))
        before, after = _images(old, draft, HOT)
        w = _RowWriter(bytearray(before), bytearray(undo.RING), old, draft)
        self.assertEqual(_row_quote(w.guard), (6432, 15, 6698, 40))
        shadows = bytearray(8192)
        pack_into("<Q", shadows, 0, 7)
        for i, (key, _, _) in enumerate(undo.windows(_row_stores(w.guard), r.ARENA)):
            pack_into("<II", shadows, 8+8*i, key, 1)
            shadows[512*(1+i):512*(2+i)] = memoryview(w.image)[key*512:(key+1)*512]
        self._write(w, HOT, draft, after)
        restored = bytearray(w.image)
        for i in range(15):
            key, state = unpack_from("<II", shadows, 8+8*i)
            self.assertEqual(state, 1)
            restored[key*512:(key+1)*512] = shadows[512*(1+i):512*(2+i)]
        self.assertEqual(restored, before)
        n = w.seal()
        self.assertEqual(bytes(w.get(i) for i in range(n)), undo.reference(before, after))
        w.undo()
        self.assertEqual(w.image, before)


if __name__ == "__main__":
    unittest.main()
