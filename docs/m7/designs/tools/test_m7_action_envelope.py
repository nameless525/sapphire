"""D40 reliable group vectors. The source parser supplies the mask and group.

One authenticated sending slot in a sparse two-player epoch. The other
slot supplies its primary separately. No transport or device measurements.
"""
from struct import error as StructError, pack
import unittest

if __package__:
    from . import test_m7_assists as assists, test_m7_project_actions as project
    from .test_m7_handoff import ACTOR, Reader, commands, read_actions, require
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_assists as assists, test_m7_project_actions as project
    from test_m7_handoff import ACTOR, Reader, commands, read_actions, require


VECTOR = 0xFF
SLOT, GROUP = 2, 6
PRIMARY = {0: 50, SLOT: 81}
EXTRA = (10, 40, 70, 90, 100, 110)
OWNERS = {50: (9, 0), 81: (12, SLOT), **{a: (a + 1, SLOT) for a in EXTRA}}
ASSIST = (0x82, b"\x02\x02")
WHISTLE = (52, b"\x07\x00")
RALLY = (42, b"\x00\x01")
# Canonical tag, (origin, source), and signed payload choices for this slot.
# The extra native source is a fixture for exact length boundaries.
REGISTRY = {
    0x82: (0x182, (0, 0), {bytes((a, b)) for a in range(3) for b in range(3)}),
    2: (2, (0, 1), {b"pause", b"slower"}),
    42: (0x142, (1, 0), {b"\0\0", b"\0\1"}),
    52: (0x152, (1, 0), {WHISTLE[1]}),
}


def entry(tag, payload):
    return pack("<BH", tag, len(payload)) + payload


def frame(group, *lists):
    """Raw construction also used to inject malformed entries."""
    body = pack("<I", group) + b"".join(pack("<H", len(row)) + row for row in lists)
    return pack("<I", len(body)) + body


def lane(size):
    require(0 < size <= 256, "record cap")
    return "short" if size <= 42 else "long"


def decode_list(data, sender, registry):
    require(data, "empty list")
    reader = Reader(data)
    actors, accepted = [], {}
    while reader.pos < len(data):
        tag = reader.word(1)
        payload = reader.take(reader.word(2))
        if tag == VECTOR:
            require(not actors and not accepted, "vector must be first and unique")
            count, tail = divmod(len(payload), ACTOR.size)
            require(1 <= count <= len(EXTRA) and not tail, "vector length")
            actors = read_actions(bytes([count]) + payload, OWNERS)
            for actor, _, slot, *_ in actors:
                require(slot == sender and actor != PRIMARY[sender], "nonprimary binding")
            continue
        require(sender == SLOT and tag in registry, "command binding")
        canonical, source, choices = registry[tag]
        require(payload in choices and source not in accepted, "payload or repeated source")
        accepted[source] = (canonical, payload)
    return actors, tuple(accepted[k] for k in sorted(accepted))


def decode(mask, wire, *, group=GROUP, sender=SLOT, primaries=((),) * 4, registry=REGISTRY):
    """Return only the merged TickActions and canonical command list per control."""
    require(type(sender) is int and sender in PRIMARY and VECTOR not in registry, "epoch binding")
    require(len(primaries) == 4 and type(group) is int and 0 <= group < 2**32, "group shape")
    require(type(mask) is int and 0 <= mask < 16 and bool(mask) == bool(wire), "missing or unsolicited")
    reader = Reader(wire)
    if mask:
        size = 4 + reader.word(4)
        lane(size)  # check the declared size before taking any body bytes
        require(size == len(wire) and reader.word(4) == group, "size or group")
    result = []
    for i in range(4):
        actors, accepted = [], ()
        if mask & (1 << i):
            actors, accepted = decode_list(reader.take(reader.word(2)), sender, registry)
        primary = []
        for row in primaries[i]:
            require(len(primary) < len(PRIMARY) and len(row) == 8
                    and PRIMARY.get(row[2]) == row[0], "primary binding")
            primary.append(tuple(row))
        actions = bytes([len(primary) + len(actors)]) + b"".join(
            pack_motion(row) for row in sorted(primary + actors))
        # Supplementary-only vectors were validated in their original
        # order, including generation and ownership, before this merge.
        if primary:
            read_actions(actions, OWNERS)
        result.append((actions, commands(accepted)))
    reader.end()
    return tuple(result)


def pack_motion(row):
    require(len(row) == 8 and all(type(v) is int for v in row), "motion shape")
    try:
        return ACTOR.pack(*row)
    except StructError as error:
        raise ValueError("motion bounds") from error


def row_bytes(actors, records):
    data = entry(VECTOR, b"".join(pack_motion(a) for a in actors)) if actors else b""
    return data + b"".join(entry(*record) for record in records)


def encode(rows, group=GROUP):
    """Sparse row index -> (supplementary v2 rows, compact commands)."""
    require(type(group) is int and 0 <= group < 2**32, "group shape")
    require(all(type(i) is int and 0 <= i < 4 for i in rows), "row index")
    mask = sum(1 << i for i in rows)
    lists = [row_bytes(*rows[i]) for i in sorted(rows)]
    wire = frame(group, *lists) if lists else b""
    decode(mask, wire, group=group)  # apply identical checks at seal and ingress
    return mask, wire


def motion(actor):
    return (actor, *OWNERS[actor], 0, 1, -127, 0, 127)


SIX = tuple(map(motion, EXTRA))
MIXED = {i: (SIX[:3], (ASSIST, WHISTLE)) for i in range(4)}


class ActionEnvelope(unittest.TestCase):
    def test_compact_group_and_projection(self):
        mask, wire = encode(MIXED)
        self.assertEqual((mask, len(wire), lane(len(wire))), (15, 248, "long"))
        self.assertEqual(wire[:13].hex(), "f4000000060000003a00ff2d00")
        self.assertEqual(wire[13:28].hex(), "0a0000000b0000000200010081007f")
        self.assertEqual(wire[58:68], assists.entry(SLOT, assists.STRONG) + project.PRESS)
        separate = b"".join(entry(VECTOR, ACTOR.pack(*a)) for a in SIX[:3])
        separate += entry(*ASSIST) + entry(*WHISTLE)
        self.assertEqual(len(frame(GROUP, *([separate] * 4))), 272)
        # Charge RPC the group and affected row lengths once.
        rpc = 8 + 4 * (2 + len(project.PRESS))
        self.assertEqual((rpc, len(wire) - rpc), (36, 212))
        primaries = ((motion(81), motion(50)),) * 4
        actions = b"\x05" + b"".join(ACTOR.pack(*motion(a)) for a in (10, 40, 50, 70, 81))
        canonical = bytes.fromhex("10000000 8201 02000000 0202 5201 02000000 0700")
        self.assertEqual(decode(mask, wire, primaries=primaries), ((actions, canonical),) * 4)
        mask, wire = encode({2: (SIX, ())})
        full, empty = decode(mask, wire, primaries=primaries)[2]
        self.assertEqual((mask, len(full), full[0], empty), (4, 121, 8, bytes(4)))
        self.assertEqual(len(frame(GROUP, *([row_bytes(SIX, ())] * 4))), 388)
        self.assertRaisesRegex(ValueError, "record cap", encode, {i: (SIX, ()) for i in range(4)})

    def test_short_and_long_include_all_framing(self):
        short = encode({0: (SIX[:1], ()), 2: ((), (ASSIST,)), 3: ((), (RALLY,))})
        long = encode({1: (SIX[:2], ())})
        for (mask, wire), length, expected in ((short, 42, "short"), (long, 43, "long")):
            self.assertEqual((len(wire), lane(len(wire))), (length, expected))
            for i, (actions, records) in enumerate(decode(mask, wire)):
                self.assertEqual(bool(actions[0] or records != bytes(4)), bool(mask & (1 << i)))
        rows = MIXED.copy()
        rows[0] = SIX[:3], (ASSIST, (2, b"pause"), WHISTLE)
        mask, wire = encode(rows)
        self.assertEqual((len(wire), lane(len(wire))), (256, "long"))
        rows[0] = SIX[:3], (ASSIST, (2, b"slower"), WHISTLE)
        self.assertRaisesRegex(ValueError, "record cap", encode, rows)
        # Also inject the otherwise well-formed longer frame at ingress.
        longer = frame(GROUP, *(row_bytes(*rows[i]) for i in range(4)))
        self.assertEqual(len(longer), 257)
        for bad in (longer, longer[:4], pack("<I", 0xffffffff)):
            self.assertRaisesRegex(ValueError, "record cap", decode, mask, bad)

    def test_existing_command_only_frames(self):
        self.assertEqual(encode({}), (0, b""))
        self.assertEqual(decode(0, b""), ((b"\0", bytes(4)),) * 4)
        self.assertEqual(encode({i: ((), (ASSIST,)) for i in range(4)}, 0),
                         (15, assists.extension(4)))
        for command, existing, canonical in ((WHISTLE, project.PRESS, project.PROJECT),
                                             (RALLY, project.rpc.group(1).reliable[-5:], 0x142)):
            mask, wire = encode({3: ((), (command,))})
            self.assertEqual(wire, project.extension(existing, mask=8).reliable)
            self.assertEqual(decode(mask, wire)[3], (b"\0", commands(((canonical, command[1]),))))
        for records in ((ASSIST, ASSIST), (WHISTLE, RALLY), ((0x80, b"\0\0"),),
                        ((0x82, b"\x03\0"),), ((52, b"\x07"),), ((99, b""),)):
            self.assertRaises(ValueError, encode, {0: ((), records)})
        self.assertRaises(ValueError, decode, 0, b"", registry={**REGISTRY, VECTOR: REGISTRY[2]})

    def test_vector_requires_authenticated_nonprimary_motion(self):
        first, second = SIX[:2]
        for actors in ((first, first), (second, first), (motion(81),), (motion(50),)):
            self.assertRaises(ValueError, encode, {1: (actors, ())})
        for index, value in enumerate((0, 99, 0, 1, 512, -128, -128, -128)):
            row = list(first)
            row[index] = value
            self.assertRaises(ValueError, encode, {1: ((row,), ())})
        neutral = first[:4] + (0, 0, 0, 0)
        self.assertRaises(ValueError, encode, {1: ((neutral,), ())})
        self.assertRaises(ValueError, decode, *encode({0: (SIX, ())}), sender=0)

    def test_primary_lane_never_smuggles_a_supplementary_actor(self):
        for bad in (((),) * 3, ((),) * 5, ((), (), (), (motion(10),))):
            self.assertRaises(ValueError, decode, 0, b"", primaries=bad)
        self.assertRaises(ValueError, decode, 0, b"", group=2**32)
        self.assertRaises(ValueError, decode, 0, b"", sender=2.0)
        self.assertRaises(ValueError, decode, False, b"")
        self.assertRaises(ValueError, encode, {True: (SIX, ())})
        self.assertRaises(ValueError, encode, {1: ((SIX[0][:4] + (True, 0, 0, 0),), ())})
        self.assertRaises(ValueError, decode, 0, b"", primaries=((motion(81),) * 3, (), (), ()))
        row = motion(50)
        result = decode(0, b"", primaries=(iter([row]), (), (), ()))
        self.assertEqual(result[0][0], b"\x01" + ACTOR.pack(*row))

    def test_no_partial_or_alternate_encodings(self):
        actor = ACTOR.pack(*SIX[0])
        vector = entry(VECTOR, actor)
        for bad in (b"", entry(VECTOR, b""), entry(VECTOR, actor[:-1]),
                    entry(VECTOR, b"\x01" + actor), vector + entry(VECTOR, ACTOR.pack(*SIX[1])),
                    project.PRESS + vector, vector + b"\0", vector[:-1]):
            self.assertRaises(ValueError, decode, 9, frame(GROUP, vector, bad))
        wire = frame(GROUP, vector)
        for mask, bad in ((0, wire), (16, wire), (1, b""), (5, wire), (1, wire[:-1]),
                          (1, wire + b"\0"), (1, frame(GROUP + 1, vector)),
                          (1, frame(GROUP, vector, vector)), (1, wire[:8] + b"\xff\xff" + vector)):
            self.assertRaises(ValueError, decode, mask, bad)


if __name__ == "__main__":
    unittest.main()
