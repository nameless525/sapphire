"""Byte-level D28/D44 placement trial. No native codec or timing claims."""

from pathlib import Path
from struct import pack
import sys
import unittest

if __package__:
    from . import test_m7_campaign_capacity as campaign
    from . import test_m7_campaign_memory as memory
    from . import test_m7_dirty_writer as undo
    from . import test_m7_market_dense as market
    from . import test_m7_regional_ecology as eco
    from .test_m7_memory import KIB, PAGE, numbers, subsystem, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_campaign_capacity as campaign
    import test_m7_campaign_memory as memory
    import test_m7_dirty_writer as undo
    import test_m7_market_dense as market
    import test_m7_regional_ecology as eco
    from test_m7_memory import KIB, PAGE, numbers, subsystem, table


D25, D28 = subsystem(25), subsystem(28)
SLICES = table(D25, "Canonical Pool 5 Slice")
PREFIX = (1, 5, 17, 4, 13, 22, 6, 10, 12)
ORDER = PREFIX + tuple(i for i in range(1, 26) if i not in PREFIX)
ARENA = int(numbers(SLICES[-1][2])[0])
SIZES = {int(row[0]): int(numbers(row[2])[0]) for row in SLICES[:-1]}
START = {s: sum(SIZES[i] for i in ORDER[:j]) for j, s in enumerate(ORDER)}
BASE = START[4]
TAIL = START[22] + SIZES[22] - int(numbers(memory.SLAB[-1][1])[0])
OCCUPANCY = TAIL + 4 * memory.SPAN
COHORT_OWNER = 5  # Distinct local fixture ID, not a registry assignment.
LAYOUT = [campaign.columns(row[:2]) for row in table(D28, "MC envelope offset")]
OVERRIDES, INPUTS, CLAIMS = (BASE + start for start, size in LAYOUT[-3:])
END = BASE + 6 * PAGE
KEYS = (*range(128, 137), 255)
MASKS = campaign.MASKS.pack(1023, 1023)
SEASON = MASKS + b'S' * (KIB - len(MASKS))
CAPACITIES = pack("<128i", *(eco.Q + i for i in range(128)))


def slot(array, stride, index):
    if (type(stride) is not int or stride <= 0 or type(index) is not int
            or type(array) not in (bytearray, memoryview)
            or not memoryview(array).c_contiguous or memoryview(array).readonly):
        raise ValueError("unbacked slot")
    span = memoryview(array).cast("B")
    if not 0 <= index < len(span) // stride:
        raise ValueError("unbacked slot")
    return span[index * stride:(index + 1) * stride]


def install_cut(write, generation, sections, *, pinned=False, previous=0):
    """Exercise one phase-4 checkpoint using already encoded owner bodies.

    Generation, previous and section tags denote physical lease generations.
    A fresh lease may receive an older census, including census zero, after
    eco.resume verifies its semantic generation against the recovery target.
    Reader state and lease tags are independent of the saved owner bodies.
    The two parts of the claims bank have no fixed ratio.
    """
    if (type(pinned) is not bool or pinned or type(generation) is not int
            or type(previous) is not int or not 0 <= previous < generation <= market.LAST
            or type(sections) is not dict or set(sections) != {4, 6, 10}
            or any(type(i) is not int for i in sections)):
        raise ValueError("busy or stale generation")
    bodies = {}
    for key, row in sections.items():
        if (type(row) is not tuple or len(row) != 2 or type(row[0]) is not int
                or row[0] != generation):
            raise ValueError("stale section generation")
        if type(row[1]) not in (bytes, bytearray, memoryview) or memoryview(row[1]).nbytes > KIB:
            raise ValueError("invalid byte extent")
        bodies[key] = bytes(row[1])
    inputs, claims = bodies[6], bodies[4] + bodies[10]
    if len(inputs) != KIB or len(claims) != KIB:
        raise ValueError("wrong extent for full trial")
    campaign.staged_keys(KEYS, len(KEYS), inputs[:campaign.MASKS.size])
    write(INPUTS, inputs)
    write(CLAIMS, claims)


def sections(generation, split):
    return {6: (generation, SEASON), 4: (generation, b'W' * split),
            10: (generation, b'R' * (KIB - split))}


def check_tail(image, lease, cohort, generation):
    """Verify the saturated private draft against independent grants before reading it.

    Only the occupancy word and four page headers are modeled here. Quota,
    generation and cursor sources in the remaining client controls are external.
    """
    market.check_lease(lease)
    if (type(cohort) is not int or cohort not in range(4)
            or lease.slots != tuple(i for i in range(4) if i != cohort)
            or type(generation) is not int or not 0 < generation <= market.LAST
            or image[OCCUPANCY:OCCUPANCY + 8] != pack("<Q", 0b1111)):
        raise ValueError("tail occupancy or grant")
    for chain, owner, revision in ((lease.slots, market.OWNER, lease.generation),
                                   ((cohort,), COHORT_OWNER, generation)):
        for ordinal, physical in enumerate(chain):
            start = TAIL + physical * memory.SPAN
            link = chain[ordinal + 1] if ordinal + 1 < len(chain) else market.END
            expected = (owner, revision, 0, ordinal, link, market.PAYLOAD, 0)
            if market.PAGE.unpack_from(image, start) != expected:
                raise ValueError("bad page header")


class CampaignReserveTests(unittest.TestCase):
    def test_slot_offsets_are_physical_bytes(self):
        image = bytearray(b'!' * 12)
        words = memoryview(image).cast('I')
        slot(words, 4, 1)[:] = b'live'
        self.assertEqual(image, b'!!!!live!!!!')
        for owner, width, index in ((words, 0, 0), (words, 1, True), (words, 4, 3),
                                    (words[::2], 1, 1), (words.toreadonly(), 4, 0)):
            with self.assertRaisesRegex(ValueError, "unbacked"):
                slot(owner, width, index)

    def test_pool_and_envelope(self):
        self.assertEqual(sorted(ORDER), list(range(1, 26)))
        self.assertEqual(sum(SIZES.values()), ARENA)
        self.assertEqual(ARENA, 43 * PAGE)
        da_sizes = {int(row[0]): int(numbers(row[3])[0]) for row in SLICES[:-1]}
        da_arena = int(numbers(SLICES[-1][3])[0])
        self.assertEqual(sum(da_sizes.values()), da_arena)
        self.assertEqual(da_arena, 348 * PAGE)
        self.assertTrue(all(start % 64 == 0 for start in START.values()))
        self.assertEqual([START[i] for i in (1, 4, 13, 22)], [0, 32768, 147456, 180224])
        self.assertEqual(SIZES[4] - (END - BASE), PAGE)
        self.assertEqual(LAYOUT[:4], [(0, 44288), (44288, 24912), (69200, 22272), (91472, 2736)])
        self.assertEqual(LAYOUT[4:], [(94208, 512), (94720, 1024), (95744, 512),
                                      (96256, KIB), (97280, KIB)])
        self.assertEqual(sum(size for _, size in LAYOUT), END - BASE)
        self.assertEqual(CLAIMS + KIB, END)
        self.assertEqual(END - INPUTS, memory.EXTRA)
        # Disjoint-stripe MC layout: BS2 ends at 94,208 (stripe 183), FD1 [94,208,94,336) in 184,
        # lossless 912 B LC5 cohort [94,720,95,632) in 185-186, BS1 overrides in 187, LC5 I/O in 188-191.
        self.assertEqual(94208 % 512, 0)
        spare = INPUTS - BASE - 94208
        self.assertEqual((spare, spare - len(CAPACITIES)), (2048, 1536))
        self.assertEqual(spare, memory.EXTRA)
        self.assertEqual(memory.stripes(0, 94208), set(range(0, 184)))
        self.assertEqual(memory.stripes(94208, 128), {184})
        self.assertEqual(memory.stripes(94720, 912), {185, 186})
        self.assertEqual(memory.stripes(OVERRIDES - BASE, len(CAPACITIES)), {187})
        self.assertEqual(memory.stripes(INPUTS - BASE, memory.EXTRA), set(range(188, 192)))

    def test_profile_bounds_and_full_brick_writes(self):
        profiles = table(D28, "Index and control")
        self.assertEqual([row[0] for row in profiles], ["MC", "DA", "UltraCarve"])
        for row, n, pages in zip(profiles, (346, 8192, 16384), (6, 136, 272)):
            blocks = (n + 3) // 4
            ctrl = 2736 if n == 346 else 8 * n
            sizes = (128 * n, 24 * 3 * n, 256 * blocks, ctrl)
            room = pages * PAGE - sum(sizes)
            self.assertEqual(campaign.columns(row[1:]), (*sizes, room, pages * PAGE))
            self.assertEqual(room, 4096 if n == 346 else 0)
            masks = sum((count + 7) // 8 for count in (n, 3 * n, blocks))
            self.assertLessEqual(masks, 2 * n)
            # Saturate all six arrays, including hash, references and controls.
            # Keep an aligned base and guard the suffix against over-clear.
            image = bytearray(b'!' * (pages * PAGE + 2 * PAGE))
            at = PAGE
            for i, (count, width) in enumerate(((n, 128), (3 * n, 24), (blocks, 256),
                                                (2 * n, 2), (n, 2),
                                                (660 if n == 346 else 2 * n, 1))):
                end = at + count * width
                span = memoryview(image)[at:end]
                span[:] = bytes([i]) * len(span)
                slot(span, width, count - 1)[:] = b'x' * width
                self.assertEqual(image[end - width:end], b'x' * width)
                with self.assertRaisesRegex(ValueError, "unbacked"):
                    slot(span, width, count)[:] = b'?' * width
                if width == 24:
                    # Neither sentinel is a writable magnitude slot.
                    for code in (0x3_FFFE, 0x3_FFFF):
                        with self.assertRaisesRegex(ValueError, "unbacked"):
                            slot(span, width, code)
                at = end
            self.assertEqual(image[:PAGE], b'!' * PAGE)
            self.assertEqual(image[at:], b'!' * (room + PAGE))
            self.assertIn(3 * n, range(1 << 18))  # Encodable yet unbacked.
            self.assertLess(3 * n, 0x3_FFFE)

    def test_exclusive_generation_and_mask_restore(self):
        image = bytearray(b'!' * ARENA)

        def write(at, body):
            memoryview(image)[at:at + len(body)] = body

        install_cut(write, 7, sections(7, 333))
        self.assertEqual(image, b'!' * INPUTS + SEASON + b'W' * 333 + b'R' * (KIB - 333)
                         + b'!' * (ARENA - END))
        before = bytes(image)
        next_cut = sections(8, 800)
        for stale in (4, 6, 10):
            with self.assertRaisesRegex(ValueError, "stale"):
                install_cut(write, 8, {k: v for k, v in next_cut.items() if k != stale})
            with self.assertRaisesRegex(ValueError, "stale"):
                install_cut(write, 8, {**next_cut, stale: sections(7, 800)[stale]}, previous=7)
        for owner in (4, 6, 10):
            with self.assertRaisesRegex(ValueError, "extent"):
                install_cut(write, 8, {**next_cut, owner: (8, next_cut[owner][1] + b'?')})
        for masks in ((1023, 511), (1022, 1023), (1023, 2047)):
            broken = campaign.MASKS.pack(*masks) + SEASON[4:]
            with self.assertRaisesRegex(ValueError, "masks"):
                install_cut(write, 8, {**next_cut, 6: (8, broken)})
        with self.assertRaisesRegex(ValueError, "busy"):
            install_cut(write, 8, next_cut, previous=7, pinned=True)
        self.assertEqual(image, before)
        install_cut(write, 8, next_cut, previous=7)
        with self.assertRaisesRegex(ValueError, "stale"):
            install_cut(write, 7, sections(7, 333), previous=8)
        self.assertEqual(image[CLAIMS:END], b'W' * 800 + b'R' * (KIB - 800))

    def test_reject_malformed_cut_before_first_write(self):
        writes = []

        def write(at, body):
            writes.append((at, body))

        for bad in (False, True, 7.0, -1, 1 << 64, 1 << 100):
            with self.assertRaises(ValueError):
                install_cut(write, bad, sections(bad, 512))
            with self.assertRaises(ValueError):
                install_cut(write, 8, sections(8, 512), previous=bad)
        cut = sections(1, 512)
        for key in cut:
            with self.assertRaises(ValueError):
                install_cut(write, 1, {float(k) if k == key else k: v for k, v in cut.items()})
            for bad in (True, 1.0, -1, 1 << 64):
                with self.assertRaises(ValueError):
                    install_cut(write, 1, {**cut, key: (bad, cut[key][1])})
        with self.assertRaises(ValueError):
            install_cut(write, 1, {**cut, 4: (1, 'W' * 512), 10: (1, 'R' * 512)})
        self.assertFalse(writes)
        # A legal final generation snapshots both banks before either store.
        witness = bytearray(b'W' * 512)
        last = sections(market.LAST, 512)
        last[4] = (market.LAST, witness)

        def mutate_source(at, body):
            witness[:] = b'?' * 512
            self.assertIs(type(body), bytes)
            write(at, body)

        install_cut(mutate_source, market.LAST, last, previous=market.LAST - 1)
        self.assertEqual(writes, [(INPUTS, SEASON), (CLAIMS, b'W' * 512 + b'R' * 512)])

    def test_restore_older_census_under_new_physical_lease(self):
        opening = {k: eco.Habitat(k) for k in KEYS}
        prepared = {k: eco.prepare(h, True) for k, h in opening.items()}
        staged = {k: row[0] for k, row in prepared.items()}
        effects = {k: row[1:] for k, row in prepared.items()}
        for lease, census in ((7, 4), (8, 0)):
            saved = eco.checkpoint(opening, staged, (), effects, {}, {}, generation=census)
            with self.assertRaisesRegex(ValueError, "stale census"):
                eco.resume(saved, KEYS, 0, staged=KEYS, generation=lease)
            restored = eco.resume(saved, KEYS, 0, staged=KEYS, generation=census)
            self.assertEqual(restored[:2], (opening, staged))
            banks = {}
            install_cut(banks.__setitem__, lease, sections(lease, 333), previous=lease - 1)
            self.assertEqual(banks[INPUTS], SEASON)

    def test_independent_save_shadow_limit(self):
        available = SIZES[12] // undo.STRIPE - 1
        self.assertEqual(available, 15)
        pair = memory.stripes(INPUTS, memory.EXTRA)
        ordinary = memory.stripes(OVERRIDES, len(CAPACITIES))
        tail = memory.stripes(TAIL, START[22] + SIZES[22] - TAIL)
        self.assertEqual(len(tail | pair), available)
        self.assertGreater(len(tail | pair | ordinary), available)
        # A second update of the ready mask needs no further before-image.
        self.assertEqual(len(pair | memory.stripes(INPUTS + 2, 2)), 4)
        pages = [memory.stripes(TAIL + i * memory.SPAN, memory.SPAN) for i in range(4)]
        self.assertEqual(sorted(len(pair | page) for page in pages), [7, 7, 8, 8])
        self.assertEqual(sorted(len(pair | page | ordinary) for page in pages), [8, 8, 9, 9])

    def test_four_price_pages_in_one_frozen_manifest(self):
        # Disjoint-stripe lossless 912 B LC5 cohort at [94,720, 95,632) (stripes 185-186),
        # with FD1 isolated at [94,208, 94,336) (stripe 184) and BS2 ending at 94,208 (stripe 183).
        fd1_start = BASE + 94_208
        start = BASE + 94_720
        compact_span = campaign.COMPACT_PAGE_SPAN
        self.assertEqual(compact_span, 912)
        self.assertEqual((fd1_start % 512, start % 512,
                          OVERRIDES - start - compact_span), (0, 0, 112))
        bs2_stripes = memory.stripes(BASE, 94_208)
        fd1_stripes = memory.stripes(fd1_start, 128)
        lc5_stripes = memory.stripes(start, compact_span)
        self.assertTrue(bs2_stripes.isdisjoint(fd1_stripes))
        self.assertTrue(bs2_stripes.isdisjoint(lc5_stripes))
        self.assertTrue(fd1_stripes.isdisjoint(lc5_stripes))
        lease = market.Lease(generation=7)
        opening = [eco.Habitat(k) for k in KEYS]
        draft = [eco.prepare(h, True, ())[0] for h in opening]
        body = b"".join(h.save()[1] for h in opening + draft)
        self.assertEqual(len(body), 1280)
        self.assertEqual(memory.minimum_live(memory.SPAN), 1215)
        self.assertLess(len(body) - 2*eco.DETAIL.size, 1215)
        self.assertGreaterEqual(len(body) - eco.DETAIL.size, 1215)
        compact_body = b"C" * campaign.COMPACT_PAGE_BODY
        cohort = market.PAGE.pack(COHORT_OWNER, 7, 0, 0, market.END, len(compact_body), 0) + compact_body
        self.assertEqual(len(cohort), compact_span)
        floor = memory.minimum_live(START[22] + SIZES[22] - TAIL)
        for exceptions in range(44, 124):
            prices = market.divergent(exceptions)
            encoded = market.pack(prices, 0, lease)
            self.assertEqual(len(encoded), market.HOT + 4 * memory.SPAN)
            live = sum(market.PAGE.unpack_from(encoded, market.HOT + i*memory.SPAN)[5]
                       for i in range(4))
            self.assertEqual(live >= floor, exceptions >= 122)
            self.assertEqual(market.restore(encoded, lease), (prices, 0))
        with self.assertRaisesRegex(ValueError, "exception capacity"):
            market.pack(market.divergent(124), 0, lease)

        image = bytearray(b"!" * ARENA)
        writer = undo.Writer(image, bytearray(undo.RING), 0, undo.RESERVE, 64)
        install_cut(writer.store, 7, sections(7, 333))
        writer.store(OVERRIDES, CAPACITIES)
        writer.store(start, cohort)
        writer.store(TAIL, encoded[market.HOT:])
        writer.store(OCCUPANCY, pack("<Q", 15))
        # Disjoint 912 B cohort uses 2 stripes (185-186) instead of 3 (184-186): 18 total.
        self.assertEqual(writer.count, 18)
        # BS2 control end at 94,208 lands in stripe 183 (completely disjoint from FD1 184 & LC5 185-186).
        control_end = BASE + 94_208
        before = bytes(image[control_end-32:control_end])
        writer.store(control_end-32, b'c' * 32)
        self.assertEqual(writer.count, 19)
        self.assertEqual(image[start:start+compact_span], cohort)
        writer.store(control_end-32, before)
        self.assertEqual(image[BASE:start], b"!" * (start - BASE))
        self.assertEqual(image[start:start+compact_span], cohort)
        self.assertEqual(image[start+compact_span:OVERRIDES], b"!" * 112)
        self.assertEqual(image[OVERRIDES:INPUTS], CAPACITIES)
        self.assertEqual(market.restore(encoded[:market.HOT] + image[TAIL:OCCUPANCY],
                                        lease), (prices, 0))
        # One more distinct stripe must undo the entire private attempt.
        with self.assertRaisesRegex(BufferError, "lockstep"):
            writer.store(END, b'x')
        self.assertEqual(image, b"!" * ARENA)

    def test_dense_market_and_two_live_generations(self):
        opening = [eco.Habitat(k) for k in KEYS]
        staged = [eco.prepare(h, True, ((1, 0, eco.FA, eco.Q),))[0] for h in opening]
        rows = [h.save() for h in opening + staged]
        body = b''.join(record for _, record in rows)
        self.assertEqual(len(body), market.PAYLOAD)
        self.assertEqual(len(body) + 2 * KIB, 3328)
        prices = market.divergent(43)
        for cohort in range(4):
            lease = market.Lease(tuple(i for i in range(4) if i != cohort))
            packed = market.pack(prices, 0, lease)
            image = bytearray(b'!' * ARENA)
            writer = undo.Writer(image, bytearray(undo.RING), 0, undo.RESERVE, 64)
            install_cut(writer.store, 7, sections(7, 333))
            self.assertEqual(writer.count, 4)
            # The hot market slice and BS1 lane totals remain with their owners.
            for i, physical in enumerate(lease.slots):
                src = market.HOT + i * memory.SPAN
                writer.store(TAIL + physical * memory.SPAN, packed[src:src + memory.SPAN])
            offset = TAIL + cohort * memory.SPAN
            header = market.PAGE.pack(COHORT_OWNER, 7, 0, 0, market.END, len(body), 0)
            writer.store(offset, header + body)
            mask = (1 << cohort) | sum(1 << i for i in lease.slots)
            writer.store(OCCUPANCY, pack("<Q", mask))
            self.assertEqual(writer.count, 15)
            writer.store(OVERRIDES, CAPACITIES)
            self.assertEqual(writer.count, 16)
            self.assertEqual(image[:OVERRIDES], b'!' * OVERRIDES)
            self.assertEqual(image[OVERRIDES:INPUTS], CAPACITIES)
            self.assertEqual(image[INPUTS:CLAIMS], SEASON)
            self.assertEqual(image[CLAIMS:END], b'W' * 333 + b'R' * (KIB - 333))
            self.assertEqual(image[END:TAIL], b'!' * (TAIL - END))
            self.assertEqual(image[OCCUPANCY + 8:], b'!' * (ARENA - OCCUPANCY - 8))
            check_tail(image, lease, cohort, 7)
            # Flip each physical page's owner, generation, reader count, ordinal,
            # next, length and reserved field. Also reject a missing or spare bit.
            damaged = bytearray(image)
            for p in range(4):
                for field in (0, 8, 16, 24, 26, 28, 30):
                    at = TAIL + p * memory.SPAN + field
                    damaged[at] ^= 1
                    with self.assertRaisesRegex(ValueError, "page header"):
                        check_tail(damaged, lease, cohort, 7)
                    damaged[at] ^= 1
            for bit in (0, 1, 2, 3, 4, 63):
                damaged[OCCUPANCY:OCCUPANCY + 8] = pack("<Q", mask ^ (1 << bit))
                with self.assertRaisesRegex(ValueError, "occupancy"):
                    check_tail(damaged, lease, cohort, 7)
            pages = [image[p:p + memory.SPAN] for p in range(TAIL, OCCUPANCY, memory.SPAN)]
            restored = packed[:market.HOT] + b''.join(pages[i] for i in lease.slots)
            self.assertEqual(market.restore(restored, lease), (prices, 0))
            with self.assertRaisesRegex(ValueError, "cold pages"):
                market.pack(market.divergent(44), 0, lease)
            data = pages[cohort][market.PAGE.size:]
            for i, h in enumerate(opening + staged):
                a = i * eco.DETAIL.size
                self.assertEqual(eco.restore(h.key, rows[i][0], data[a:a + eco.DETAIL.size]), h)
            writer.seal()
            writer.undo()
            self.assertEqual(image, b'!' * ARENA)


if __name__ == "__main__":
    unittest.main()
