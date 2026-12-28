"""D35 and D40 flag vectors at M6 185b06b4.

Start from decoded Progress or a live G1 table. Compare the flag contribution
to StateHasher, not a full checksum. The v4 payload is a proposed IDL fixture.
"""
from dataclasses import dataclass
from struct import Struct, pack
import unittest


CAP = 256
QUEUE_LEN = 64
MIN, MAX = -(1 << 31), (1 << 31) - 1
SIGNED, BOOLEAN = "SignedFlagValue", "boolean"
PAYLOAD = Struct("<Ii12s")

# Name::new, XXH3-64 of each UTF-8 spelling without a newline (xxhsum -H3).
# The first three rows follow content/flags.ron. The chunk uses another order.
WARD, GUIDE, ANSWER = 0x5770435413fcd852, 0xc98d0818eb0be0c2, 0x4eff3530eb4d6d77
OVERHEAD = 0x7a7952ddd4f92397
FIGHT = WARD, ANSWER, OVERHEAD
CONDITIONS = WARD, GUIDE
LEGACY = (("ward_lit", WARD, SIGNED), ("met_guide", GUIDE, SIGNED),
          ("ward_answered", ANSWER, SIGNED))
SCHEMA = LEGACY + (("signal_heard", 0x7829601e6617a3b3, BOOLEAN),
                   ("shared_witness", 0xaf50a4b45d14c2e6, BOOLEAN))


def exact(value, low=MIN, high=MAX):
    """Luau number boundary, including -0.0. No truthiness or text conversion."""
    if type(value) not in (int, float) or not low <= value <= high or int(value) != value:
        raise ValueError("non-integral or out of range")
    return int(value)


def resolve(chunk, place):
    return chunk[exact(place, 1, min(len(chunk), 0xffffffff)) - 1]


class HookFault(ValueError):
    def __init__(self, discarded):
        super().__init__("G1 binding or queue fault")
        self.discarded = discarded


def hook_queue(commands, prior, decode):
    """M6 set_flag and slow_motion each take two numbers and one queue slot.

    Earlier hooks own 'prior' entries. A fault marks this hook for rollback
    while the VM continues, so a later successful push also counts as discarded.
    """
    if type(prior) is not int or not 0 <= prior <= QUEUE_LEN:
        raise ValueError("invalid opening queue length")
    pending = []
    fault = False

    def number(arg):
        nonlocal fault
        if type(arg) in (int, float):
            return arg
        # bindings.rs::number sets the fault bit and supplies zero to api.rs.
        fault = True
        return 0

    for first, second in commands:
        try:
            command = decode(number(first), number(second))
        except ValueError:
            fault = True
            continue
        if prior + len(pending) < QUEUE_LEN:
            pending.append(command)
        else:
            fault = True
    if fault:
        raise HookFault(len(pending))
    return tuple(pending)


def check_rows(rows):
    if type(rows) is not tuple or any(type(row) is not tuple for row in rows):
        raise ValueError("mutable flag table")
    last = -1
    for name, value in rows:
        if (type(name) is not int or not last < name < 1 << 64
                or type(value) is not int or not MIN <= value <= MAX):
            raise ValueError("invalid sorted flag rows")
        last = name


@dataclass(frozen=True)
class G1:
    rows: tuple = ()
    refused: int = 0

    def __post_init__(self):
        check_rows(self.rows)
        if len(self.rows) > CAP or type(self.refused) is not int or not 0 <= self.refused < 1 << 64:
            raise ValueError("invalid live table")

    def flag(self, chunk, place):
        return dict(self.rows).get(resolve(chunk, place), 0)

    def apply(self, chunk, commands, *, prior=0):
        # Prior commands in this fixture are marks. Table refusals happen
        # at the drain, after the hook has returned successfully.
        pending = hook_queue(commands, prior, lambda p, v: (resolve(chunk, p), exact(v)))
        entries, refused = dict(self.rows), self.refused
        for name, value in pending:
            if len(entries) == CAP and name not in entries:
                refused += 1
            else:
                entries[name] = value
        return G1(tuple(sorted(entries.items())), refused)

    def contribution(self):
        if not self.rows and not self.refused:
            return b""
        return (pack("<I", len(self.rows)) +
                b"".join(pack("<Qi", *pair) for pair in self.rows) + pack("<Q", self.refused))

    def values(self, previous):
        check_rows(previous)
        merged = dict(previous)
        merged.update(self.rows)
        return tuple(sorted(merged.items()))


def run_start(progress):
    """Matching zone. Unknown names stay in the save, even when their value is zero."""
    check_rows(progress)
    known = {name for _, name, _ in LEGACY}
    return (G1(tuple((n, v) for n, v in progress if n in known and v)),
            tuple(n for n, _ in progress if n not in known))


def port_key(chunk, place):
    name = resolve(chunk, place)
    for key, registered, _ in LEGACY:
        if name == registered:
            return key
    raise ValueError("unregistered legacy flag")


@dataclass(frozen=True)
class World:
    """Typed v4 snapshot. Occupied rows are (bound ordinal, signed raw word)."""
    schema: tuple = SCHEMA
    rows: tuple = ()

    def __post_init__(self):
        if type(self.schema) is not tuple or any(type(row) is not tuple for row in self.schema):
            raise ValueError("mutable schema")
        keys, names = set(), set()
        for key, name, kind in self.schema:
            if (type(key) is not str or not key or key in keys or name in names
                    or type(name) is not int or not 0 <= name < 1 << 64
                    or kind not in (SIGNED, BOOLEAN)):
                raise ValueError("invalid schema")
            keys.add(key)
            names.add(name)
        if not set(LEGACY).issubset(self.schema):
            raise ValueError("missing or retyped legacy key")
        check_rows(self.rows)
        for index, word in self.rows:
            if index >= len(self.schema) or self.schema[index][2] == BOOLEAN and word not in (0, 1):
                raise ValueError("invalid bound value")

    @classmethod
    def start(cls, progress, schema=SCHEMA):
        # Only an M6 Progress start filters zeros. The caller keeps the
        # original file and ignored values outside this typed namespace.
        opening, ignored = run_start(progress)
        by_name = dict(opening.rows)
        return cls(schema, tuple((i, by_name[name]) for i, (_, name, _) in enumerate(schema)
                                 if name in by_name)), ignored

    @classmethod
    def restore(cls, pin, saved_schema, rows):
        if pin != saved_schema:
            raise ValueError("different schema")
        return cls(saved_schema, rows)

    def binding(self, key):
        for i, (text, _, kind) in enumerate(self.schema):
            if type(key) is str and key == text:
                return i, kind
        raise ValueError("unregistered flag")

    def read(self, key):
        index, kind = self.binding(key)
        word = dict(self.rows).get(index, 0)
        return bool(word) if kind == BOOLEAN else word

    def stage(self, key, value):
        index, kind = self.binding(key)
        if kind == BOOLEAN:
            if type(value) is not bool:
                raise ValueError("Boolean required")
            word = int(value)
        else:
            word = exact(value)
        return PAYLOAD.pack(index, word, bytes(12))

    def publish(self, pin, commands, room=32):
        """One preauthorized group. The caller owns the pinned schema and room."""
        if self.schema != pin or type(room) is not int or not 0 <= len(commands) <= room <= 32:
            raise ValueError("schema or capacity")
        entries = dict(self.rows)
        for command in commands:
            if type(command) is not bytes or len(command) != PAYLOAD.size:
                raise ValueError("payload size")
            index, word, tail = PAYLOAD.unpack(command)
            if (tail != bytes(12) or index >= len(pin)
                    or pin[index][2] == BOOLEAN and word not in (0, 1)):
                raise ValueError("malformed command")
            entries[index] = word
        return World(pin, tuple(sorted(entries.items())))


class FlagSchema(unittest.TestCase):
    def test_g1_beat_matches_debug_trace_at_185b06b4(self):
        # At beat 2 the arena probe marks board[0], queues a flag, then
        # reads it into board[1]. Beat 3 reads it again into board[2].
        def observe(value):
            before = G1()
            board = [77, before.flag(FIGHT, 1), 0]
            try:
                after = before.apply(FIGHT, [(1, value)])
            except ValueError:
                # A binding fault rolls back the hook, including earlier
                # board writes. No capacity refusal was attempted.
                after, board = before, [0, 0, 0]
            board[2] = after.flag(FIGHT, 1)
            return board, len(after.rows), after.refused

        for value in (MIN, -3, 0, MAX):
            self.assertEqual(observe(value), ([77, 0, value], 1, 0))
        for value in (MAX + 1, 1.5, float("nan"), True, None, "7"):
            self.assertEqual(observe(value), ([0, 0, 0], 0, 0))

    def test_exact_numbers_and_one_based_chunk_places(self):
        for place in (False, 0, -1, 1.5, 4, 1 << 32, "1", float("inf"), float("nan")):
            self.assertRaises(ValueError, G1().flag, FIGHT, place)
            self.assertRaises(ValueError, port_key, FIGHT, place)
        self.assertEqual(port_key(FIGHT, 2.0), "ward_answered")
        self.assertEqual(port_key(CONDITIONS, 2), "met_guide")
        # Position 3 is a valid name in the fight chunk, but names a move.
        self.assertEqual(G1().flag(FIGHT, 3), 0)
        self.assertRaises(ValueError, port_key, FIGHT, 3)
        self.assertRaises(ValueError, World().read, "overhead")
        self.assertRaises(ValueError, World().stage, "overhead", 1)
        for value in (MIN - 1, MAX + 1, 1.5, float("nan"), float("inf"), "1", True, None):
            self.assertRaises(ValueError, G1().apply, FIGHT, [(1, 7), (2, value)])
            self.assertRaises(ValueError, World().stage, "ward_lit", value)

    def test_g1_checksum_zero_occupancy_and_capacity(self):
        blank = G1()
        explicit = blank.apply(FIGHT, [(1, -0.0)])
        self.assertEqual(blank.flag(FIGHT, 1), explicit.flag(FIGHT, 1))
        self.assertEqual(blank.contribution(), b"")
        self.assertEqual(explicit.contribution(), bytes.fromhex(
            "01000000 52d8fc1354437057 00000000 0000000000000000"))
        chunk = tuple(range(257))
        full = blank
        for high in range(CAP, 0, -QUEUE_LEN):  # Four separately drained steps.
            full = full.apply(chunk, [(i, 0) for i in range(high, high-QUEUE_LEN, -1)])
        self.assertEqual(len(full.rows), CAP)
        out = full.apply(chunk, [(257, 0), (256, -3), (257, 5)])
        self.assertEqual(out.rows, full.rows[:-1] + ((255, -3),))
        self.assertEqual(out.refused, 2)
        # A later fault never reaches Flags::set, even for a new name.
        with self.assertRaises(HookFault) as caught:
            out.apply(chunk, [(257, 1)] * (QUEUE_LEN + 1))
        self.assertEqual((caught.exception.discarded, out.refused), (QUEUE_LEN, 2))
        self.assertEqual((out.flag(chunk, 256), out.flag(chunk, 257)), (-3, 0))
        self.assertEqual(out.contribution()[-12:], bytes.fromhex("fdffffff 0200000000000000"))
        self.assertNotEqual(out.contribution(), G1(out.rows).contribution())

    def test_g1_queue_fault_precedes_table_drain(self):
        opening = G1().apply(FIGHT, [(1, 3)])
        for prior in range(QUEUE_LEN + 1):
            slots = QUEUE_LEN - prior
            writes = [(1, -7)] * slots
            result = opening.apply(FIGHT, writes, prior=prior)
            self.assertEqual(result.flag(FIGHT, 1), -7 if slots else 3)
            with self.assertRaises(HookFault) as caught:
                opening.apply(FIGHT, writes + [(1, 8)], prior=prior)
            self.assertEqual(caught.exception.discarded, slots)
            self.assertEqual(opening, G1(((WARD, 3),)))
        for prior in (-1, True, 65):
            self.assertRaises(ValueError, opening.apply, FIGHT, (), prior=prior)
        # Wrong type supplies zero and can still enqueue. A numeric value
        # outside i32 cannot. The hook keeps running after either fault.
        for bad, discarded in (("7", 3), (MAX+1, 2)):
            with self.assertRaises(HookFault) as caught:
                opening.apply(FIGHT, [(1, 4), (1, bad), (1, 6)])
            self.assertEqual(caught.exception.discarded, discarded)

    def test_progress_ignores_unknowns_but_preserves_them_on_rewrite(self):
        unknown = SCHEMA[3][1]  # even though a new Boolean now has that spelling
        previous = tuple(sorted(((WARD, 0), (GUIDE, -3), (unknown, 1), (OVERHEAD, 0))))
        start, ignored = run_start(previous)
        self.assertEqual((start.rows, start.refused), (((GUIDE, -3),), 0))
        self.assertEqual(ignored, tuple(sorted((unknown, OVERHEAD))))
        self.assertEqual(start.values(previous), previous)
        newer = start.apply(CONDITIONS, [(2, 0)]).values(previous)
        self.assertEqual(dict(newer), {**dict(previous), GUIDE: 0})
        world, warnings = World.start(previous, SCHEMA[::-1])
        self.assertEqual(warnings, ignored)
        self.assertEqual(world.read("met_guide"), -3)
        self.assertIs(world.read("signal_heard"), False)
        self.assertEqual(len(world.rows), 1)
        for bad in (previous[::-1], previous + previous, ((WARD, True),), ((WARD, 0.0),)):
            self.assertRaises(ValueError, World.start, bad)

    def test_typed_writes_are_invisible_until_commit_and_round_trip(self):
        world = World()
        for value in (MIN, -3.0, -0.0, 1, MAX):
            key = port_key(FIGHT, 1)
            command = world.stage(key, value)
            self.assertEqual(command, bytes(4) + pack("<i", int(value)) + bytes(12))
            self.assertEqual(world.read(key), 0)
            out = world.publish(SCHEMA, [command, world.stage("signal_heard", False)])
            restored = World.restore(SCHEMA, out.schema, out.rows)
            self.assertEqual(len(restored.rows), 2)
            self.assertIs(type(restored.read(key)), int)
            self.assertEqual(restored.read(key), G1().apply(FIGHT, [(1, value)]).flag(FIGHT, 1))
            self.assertIs(restored.read("signal_heard"), False)
            self.assertRaises(ValueError, World.restore, SCHEMA[::-1], out.schema, out.rows)
        for value in (0, 1, -1, 0.0, "true", None):
            self.assertRaises(ValueError, world.stage, "shared_witness", value)
        self.assertEqual(world.rows, ())

    def test_no_retyping_or_partial_group(self):
        world = World()
        for schema in ((("ward_lit", WARD, BOOLEAN),) + SCHEMA[1:],
                       SCHEMA + (("alias", WARD, SIGNED),), SCHEMA + SCHEMA[:1]):
            self.assertRaises(ValueError, World, schema)
        valid = world.stage("shared_witness", True)
        for bad in (valid[:-1], valid + b"x", valid[:-1] + b"x", PAYLOAD.pack(5, 0, bytes(12)),
                    PAYLOAD.pack(3, 2, bytes(12))):
            self.assertRaises(ValueError, world.publish, SCHEMA, [valid, bad])
        self.assertRaises(ValueError, world.publish, SCHEMA, [valid], room=0)
        self.assertRaises(ValueError, world.publish, SCHEMA[::-1], [valid])
        self.assertEqual(world.rows, ())
        self.assertIs(world.publish(SCHEMA, [valid]).read("shared_witness"), True)


if __name__ == "__main__":
    unittest.main()
