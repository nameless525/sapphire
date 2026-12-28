"""D32/D35/D37 single-key patrol. Model the host protocol, not a Wasm VM."""

from dataclasses import dataclass, replace
from itertools import product
import unittest


class BadPrefix(ValueError):
    """A corrupt producer or checkpoint stops the step, even on a hidden row."""


class Fault(Exception):
    """A guest fault discards that batch only."""


@dataclass(frozen=True)
class Row:
    seq: int
    op: str
    rev: int
    run: int = 7
    key: str = "harbor_watch"


@dataclass(frozen=True)
class Machine:
    high: int = None
    opened: bool = False
    occupied: bool = False
    releases: int = 0  # oracle counters, outside the three persisted cells
    writes: int = 0


def retire(state, row, claim=False):
    if row.op == "start":
        if state.opened or (state.high is not None and row.rev <= state.high):
            raise BadPrefix
        return replace(state, high=row.rev, opened=True, occupied=claim)
    if not state.opened or row.rev != state.high:
        raise BadPrefix
    if row.op == "change":
        return state
    if row.op not in ("failed", "completed"):
        raise BadPrefix
    return replace(state, opened=False, occupied=False,
                   releases=state.releases + state.occupied)


def check_cut(state, rows, live, *, delivered=0, run=7, repeatable=True):
    if (type(delivered) is not int or not 0 <= delivered < 2**64 - len(rows)
            or type(state.opened) is not bool or type(state.occupied) is not bool
            or (state.occupied and not state.opened) or (state.opened and state.high is None)):
        raise BadPrefix
    if live is not None and type(live) is not int:
        raise BadPrefix
    def valid(rev):
        return type(rev) is int and (0 < rev < 2**64 if repeatable else rev == 0)
    if state.high is not None and not valid(state.high):
        raise BadPrefix
    for seq, row in enumerate(rows, delivered + 1):
        if (type(row.seq) is not int or type(row.run) is not int or not valid(row.rev)
                or (row.run, row.key, row.seq) != (run, "harbor_watch", seq)):
            raise BadPrefix
        state = retire(state, row)
    if (state.high if state.opened else None) != live:
        raise BadPrefix


def frames(count):
    for ordinal in range(count):
        for op in ("begin", "write", "end"):
            yield op, ordinal


def guest(before, rows, mask, program=None, *, quarantined=False, revoked=False):
    """One entry. Only public ordinals cross the boundary. 'write' runs the patrol."""
    if len(rows) > 16 or type(mask) is not int or not 0 <= mask < 1 << len(rows):
        raise BadPrefix
    visible = bin(mask).count("1")
    entered = bool(visible) and not quarantined
    state = before
    source = ordinal = 0
    opened = claimed = False
    try:
        if entered:
            for op, index in frames(visible) if program is None else program:
                if type(index) is not int or index != ordinal or ordinal >= visible:
                    raise Fault
                if op == "begin" and not opened:
                    while not mask & (1 << source):
                        state = retire(state, rows[source])
                        source += 1
                    opened = True
                elif op == "end" and opened:
                    state = retire(state, rows[source], claimed)
                    source += 1
                    ordinal += 1
                    opened = claimed = False
                elif op == "write" and opened:
                    if claimed:
                        raise Fault  # a second atomic start cannot succeed
                    claimed = rows[source].op == "start"
                    state = replace(state, writes=state.writes + 1)
                else:
                    raise Fault
            if opened or ordinal != visible:
                raise Fault
        for row in rows[source:]:
            state = retire(state, row)
        if revoked:
            raise Fault  # failed final grant check, even after the last end
        return state, int(entered), False
    except Fault:
        state = before
        for row in rows:
            state = retire(state, row)
        return state, int(entered), True


def dispatch(before, rows, live, packs, trace, *, others=12, tickets=4, visits=10,
             log_used=13, revoked=()):
    """One Luau hook per row. Each pack declares one private patrol in this phase."""
    count = len(rows)
    check_cut(before, rows, live)
    if (len(set(packs)) != len(packs) or others + count > 14 or
            count + len(packs) > tickets or count * (1 + 2 * len(packs)) > visits or
            log_used + 3 > 16):
        raise BadPrefix
    # Typed rows and credits stay pinned through both passes and late failure.
    pinned = tuple(row.seq for row in rows)
    states = {"luau": before}
    for row in rows:
        trace.append(("luau", row.seq))
        states["luau"] = retire(states["luau"], row, row.op == "start")
    for pack in packs:
        trace.append((pack, pinned))
        states[pack], _, _ = guest(before, rows, (1 << count) - 1, revoked=pack in revoked)
    return states, pinned, pinned[-1] if pinned else 0


def prefixes(rev, opened, depth):
    if depth:
        for op in ("change", "failed", "completed") if opened else ("start",):
            current = rev + (op == "start")
            first = (Row(5 - depth, op, current),)
            yield first
            for tail in prefixes(current, op in ("start", "change"), depth - 1):
                yield first + tail


class GuestQuestTests(unittest.TestCase):
    old = Machine(1, True, True)
    rows = (Row(1, "failed", 1), Row(2, "start", 2))

    def test_native_first_then_pack_order_and_last_reader(self):
        # Two credits plus twelve held elsewhere. Four arbitration candidates:
        # two native/Luau groups and one per guest, including the denied batch.
        trace = []
        states, retired, delivered = dispatch(self.old, self.rows, 2, ("b", "a"), trace,
                                              revoked={"b"})
        self.assertEqual(trace, [("luau", 1), ("luau", 2), ("b", (1, 2)), ("a", (1, 2))])
        self.assertEqual(states["luau"], Machine(2, True, True, 1))
        self.assertEqual(states["b"], Machine(2, True, False, 1))
        self.assertEqual(states["a"], Machine(2, True, True, 1, 2))
        self.assertEqual((retired, delivered), ((1, 2), 2))

    def test_shared_admission_precedes_every_handler(self):
        for shortage in (dict(others=13), dict(tickets=3), dict(visits=9), dict(log_used=14)):
            trace = []
            with self.assertRaises(BadPrefix):
                dispatch(self.old, self.rows, 2, ("b", "a"), trace, **shortage)
            self.assertEqual(trace, [])
        # The fourteenth row must survive projection even when the first 13 disappear.
        full = tuple(Row(i, "change", 1) for i in range(1, 14)) + (Row(14, "failed", 1),)
        self.assertEqual(guest(self.old, full, 1 << 13, frames(1)),
                         (Machine(1, False, False, 1, 1), 1, False))

    def test_host_cursor_and_fault_after_provisional_restart(self):
        valid = list(frames(2))
        for mask in (-1, True, 4, 1 << 16):
            self.assertRaises(BadPrefix, guest, self.old, self.rows, mask)
        for malformed in ([], valid[1:], valid[3:], valid[:1] * 2, valid[:-1],
                          [("begin", False)] + valid[1:],
                          valid[:2] + [("write", 1)], valid[:5] + valid[4:],
                          valid + valid, valid + [("trap", 2)]):
            self.assertEqual(guest(self.old, self.rows, 3, malformed),
                             (Machine(2, True, False, 1), 1, True))
        rows = self.rows + (Row(3, "completed", 2),)
        # Release only the original binding. The provisional start never committed.
        self.assertEqual(guest(self.old, rows, 7, valid + [("trap", 2)]),
                         (Machine(2, False, False, 1), 1, True))

    def test_hidden_terminal_and_start_no_wake(self):
        self.assertEqual(guest(self.old, self.rows, 0), (Machine(2, True, False, 1), 0, False))
        self.assertEqual(guest(self.old, self.rows, 3, quarantined=True),
                         guest(self.old, self.rows, 0))
        self.assertEqual(guest(self.old, self.rows, 2, frames(1)),
                         (Machine(2, True, True, 1, 1), 1, False))
        self.assertEqual(guest(self.old, self.rows, 1, frames(1)),
                         (Machine(2, True, False, 1, 1), 1, False))

    def test_stale_rows_stop_even_when_hidden(self):
        skipped = replace(self.old, occupied=False)
        check_cut(skipped, self.rows, 2)
        for state, rows in [
            (replace(skipped, opened=False), self.rows),
            (skipped, (Row(1, "start", 2),)),
            (self.old, (replace(self.rows[0], run=8), self.rows[1])),
            (self.old, (replace(self.rows[0], key="other"), self.rows[1])),
            (self.old, self.rows[::-1]),
            (self.old, (self.rows[0], Row(2, "start", 2**64))),
            (self.old, self.rows + (Row(3, "failed", 1),)),
        ]:
            with self.assertRaises(BadPrefix):
                check_cut(state, rows, 2)
        with self.assertRaises(BadPrefix):
            guest(self.old, self.rows + (Row(3, "failed", 1),), 0)
        one = (Row(1, "start", 0), Row(2, "completed", 0))
        check_cut(Machine(), one, None, repeatable=False)
        closed = guest(Machine(), one, 3)[0]
        self.assertEqual(closed, Machine(0, False, False, 1, 2))
        for op in ("start", "completed"):
            with self.assertRaises(BadPrefix):
                check_cut(closed, (Row(3, op, 0),), 0 if op == "start" else None,
                          repeatable=False, delivered=2)

    def test_cut_never_coerces_a_revision_or_wraps_the_cursor(self):
        last = 2**64 - 1
        rows = (Row(last, "change", 1),)
        check_cut(self.old, rows, 1, delivered=last - 1)
        check_cut(self.old, (), 1, delivered=last)
        for state, batch, live, cursor in (
                (self.old, (Row(last + 1, "change", 1),), 1, last),
                (replace(self.old, high=True), (), 1, 0),
                (replace(self.old, opened=1), (), 1, 0),
                (self.old, (Row(True, "change", 1),), 1, 0),
                (self.old, (Row(1, "change", 1.0),), 1, 0),
                (self.old, (), True, 0), (self.old, (), 1, -1)):
            with self.subTest(state=state, batch=batch), self.assertRaises(BadPrefix):
                check_cut(state, batch, live, delivered=cursor)

    def test_all_short_prefixes_visibility_and_fault_positions(self):
        # Independent oracle from the last start, final event and visibility.
        for high in (2**53, 2**64 - 3):
            before = Machine(high, True, True, writes=3)
            for rows in prefixes(high, True, 4):
                opened = rows[-1].op in ("start", "change")
                last = max((i for i, r in enumerate(rows) if r.op == "start"), default=-1)
                rev = rows[-1].rev
                check_cut(before, rows, rev if opened else None)
                fallback = Machine(rev, opened, last < 0 and opened,
                                   int(last >= 0 or not opened), 3)
                for flags in product((False, True), repeat=len(rows)):
                    mask = sum(1 << i for i, flag in enumerate(flags) if flag)
                    state, entries, fault = guest(before, rows, mask)
                    self.assertEqual((entries, fault), (int(any(flags)), False))
                    self.assertEqual((state.high, state.opened, state.occupied, state.writes),
                                     (rev, opened, opened and (last < 0 or flags[last]), 3 + sum(flags)))
                    program = list(frames(sum(flags)))
                    for i in range(len(program)):
                        trap = program[:i] + [("trap", i // 3)]
                        self.assertEqual(guest(before, rows, mask, trap), (fallback, 1, True))


if __name__ == "__main__":
    unittest.main()
