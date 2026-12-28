"""D13 film history, D13/D37 skip and D43 focus traces on reference states."""

from fractions import Fraction
import hashlib
from struct import pack
from typing import NamedTuple, Optional, Union
import unittest

if __package__:
    from . import m7_api
    from .test_m7_runtime import Pump, Row, State
    from .test_m7_scene_epoch import Sequence
    from .test_m7_voice import Turn
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api
    from test_m7_runtime import Pump, Row, State
    from test_m7_scene_epoch import Sequence
    from test_m7_voice import Turn


class Binding(NamedTuple):
    run: int = 10
    epoch: int = 3
    timeline: int = 7
    played: int = 5
    cast: int = 19


class Vote(NamedTuple):
    slot: int
    binding: Union[Binding, Turn] = Binding()
    origin: str = "StageScript"
    kind: str = "TimelineSkipVote"

    def encode(self, deadline=None):
        """Fixture registry for solo slot 0 and co-op slot 1. Only co-op has wire bytes."""
        if self.slot not in (0, 1) or self.origin != "StageScript":
            raise ValueError("unregistered source")
        if self.kind == "TimelineSkipVote" and isinstance(self.binding, Binding) and deadline is None:
            tag, body = 40 + self.slot, pack("<IQQ", *self.binding[2:])
        elif self.kind == "LineSkip" and isinstance(self.binding, Turn):
            t = self.binding
            tag, body = 42 + self.slot, pack("<4I", t.session, t.node, t.turn, t.revision)
            if deadline is not None:
                body += pack("<Q", deadline)
        else:
            raise ValueError("target mismatch")
        wire = pack("<BH", tag, len(body)) + body if self.slot else None
        return wire, pack("<HI", 256 + tag, len(body)) + body

    def admit(self, log, control, row_sequence, *, coop=None, deadline=None):
        """Check one replay row against its mode and pinned epoch, before settlement."""
        if not 0 <= control < 2**64 - 1:  # reserve the next cursor
            raise ValueError("control")
        if coop is None:
            if self.slot != 0 or row_sequence != 0:
                raise ValueError("solo envelope")
            sequence = control
        else:
            first, base = coop
            sequence = base + (control - first)
            if (self.slot != 1 or not 0 <= first <= control or not 0 <= base <= sequence < 2**32
                    or row_sequence != sequence):
                raise ValueError("co-op envelope")
        _, canonical = self.encode(deadline)
        # Each registered kind has its own command source for this slot.
        key = self.binding.run, self.binding.epoch, self.slot, self.origin, self.kind, sequence
        entry = control, canonical
        if key in log:
            if log[key] != entry:
                raise ValueError("conflicting retry")
            return None
        log[key] = entry
        return key


class Focus(NamedTuple):
    """One approved winner, even when both film and dialogue are visible."""
    target: Union[Binding, Turn, None] = Binding()
    slot: int = 1
    device: int = 3
    mapping: int = 5
    revision: int = 4
    enabled: bool = True

    @property
    def operation(self):
        return {Binding: "request_skip_vote", Turn: "request_line_skip"}.get(type(self.target))


class Controls:
    """One physical switch and one directed UI callback. Sequence numbers are local."""
    def __init__(self, focus=Focus(), live=True):
        self.focus = focus
        self.live = live
        self.photo = self.down = False
        self.last = 0
        self.pending = None

    def change(self, focus):
        self.focus = focus
        self.pending = None  # invalidate through blur and return, even to the same target

    def event(self, sequence, source, calls=()):
        if sequence <= self.last:
            return
        self.last = sequence
        if source == "up":
            self.down = False
            return
        if source == "skip":
            if self.down:
                return
            self.down = True
        elif source == "ui":
            # Only the first attempt inside the dedicated callback can consume it.
            if not calls or calls[0] != self.focus.operation:
                return
        else:
            return
        if self.focus.enabled and self.focus.operation and not self.photo:
            if self.pending is None or (source == "skip" and self.pending[0] == "ui"):
                self.pending = source, self.focus  # one attempt per source, mapped first

    def local(self, enter=False, back=False):
        if enter or back:
            self.photo = enter and not back
            self.change(self.focus)

    def seal(self, credit=True):
        if self.photo and not self.live:
            return None  # G4 stops control production, unlike a CB6 pause
        pending, self.pending = self.pending, None
        if not credit or pending is None or pending[1] != self.focus:
            return ()
        f = self.focus
        kind = "LineSkip" if isinstance(f.target, Turn) else "TimelineSkipVote"
        return (Vote(f.slot, f.target, kind=kind),)


class Control(NamedTuple):
    movement: int = 1
    vote: tuple = ()  # all fixture controls require agreement in Pump
    rate_change: Optional[int] = None


class Run(NamedTuple):
    binding: Binding = Binding()
    roster: tuple = (0,)
    host_slot: int = 0
    policy: str = "Unanimous"
    move_owner: Optional[int] = None
    mask: int = 0
    skipped: bool = False
    held: int = 9
    real: int = 0
    clock: State = State()
    scale: int = 1000
    world: int = 0
    events: tuple = ()

    @property
    def rate(self):
        return self.clock.rate

    def rebind(self, **changes):
        return self._replace(binding=self.binding._replace(**changes), mask=0)

    def settle(self, vote):
        if (self.skipped or not (self.real or self.held) or self.move_owner is not None
                or self.binding != vote.binding or vote.slot not in self.roster
                or vote.kind != "TimelineSkipVote" or vote.origin != "StageScript"):
            return self
        mask = self.mask | (1 << vote.slot)
        count = bin(mask).count("1")
        passed = {"HostOnly": vote.slot == self.host_slot,
                  "Majority": 2 * count > len(self.roster),
                  "Unanimous": count == len(self.roster)}[self.policy]
        return self._replace(skipped=passed, mask=0 if passed else mask)

    def apply(self, row):
        current = self
        for vote in row.vote:
            current = current.settle(vote)
        if self.real:
            # Even the control closing the gate cannot carry.
            rate = self.rate if row.rate_change is None else row.rate_change
            return current._replace(real=0 if current.skipped else self.real - 1,
                                    clock=self.clock._replace(rate=rate))
        clock = self.clock.apply(Row(0 if self.held else row.movement, row.rate_change))
        if clock.steps == self.clock.steps:
            return current._replace(clock=clock)
        events = self.events
        if self.held:
            # Fixture scale beat at step 0, clear at end. Two simultaneous final events.
            beats = {9: ("start",), 5: ("middle",), 1: ("end", "reward")}
            events += tuple((clock.steps, name) for name in beats.get(self.held, ()))
        elif clock.steps == 1:  # Real has only tick-zero events
            events = ((clock.steps, "end"), (clock.steps, "reward"))
        return current._replace(clock=clock, world=self.world + self.scale,
                                scale=500 if self.held > 1 else 1000,
                                held=max(0, self.held - 1), events=events,
                                mask=0 if self.held <= 1 else current.mask)


class Media:
    """One local view. An old completion may arrive after seek or skip."""

    def __init__(self, binding):
        self.binding = binding
        self.generation = 1
        self.scene = Sequence(epoch=11)
        self.markers = []

    def seek(self):
        self.scene.cut()
        self.generation += 1

    def release(self, state):
        if state.skipped and self.binding == state.binding:
            self.scene.cut()
            self.binding = None
            self.generation += 1

    def complete(self, generation, marker):
        if self.binding and generation == self.generation:
            self.markers.append(marker)


class CinemaTests(unittest.TestCase):
    def test_fenced_center_retry_excludes_extra_exposure(self):
        # One projected axis, two UNORM16 position halves, origin zero.
        old, current = Fraction(33, 4), Fraction(273, 4)
        def pack_exact(pixel, step=Fraction(1, 16)):
            code = round(pixel / step)
            if not 0 <= code < 65536 or code * step != pixel:
                raise ValueError("inexact history")
            return code

        with self.assertRaises(ValueError):
            pack_exact(old, Fraction(1, 2))
        for n in (15, 16):
            # 180-degree shutter, linear 60 px per frame. The center tap
            # exists only for odd n. The last tap is never the center here.
            taps = [current + 60 * Fraction(2*i + 1 - n, 4*n) for i in range(n)]
            self.assertEqual(taps.count(current), n % 2)
            halves, accepted = [pack_exact(old), None], 0
            pending = set()
            def write(pixel):
                if pending:
                    raise BufferError("scratch still read")
                halves[1 - accepted] = pack_exact(pixel)

            traces = []
            for verified in (False, True):
                exposure = []
                for tap in taps:
                    write(tap)
                    pending.update(("color", "transparent"))
                    exposure.append(Fraction(halves[1 - accepted], 16))
                    pending.remove("color")
                    with self.assertRaises(BufferError):
                        write(current)
                    pending.remove("transparent")
                self.assertNotEqual(halves[1 - accepted], pack_exact(current))
                write(current)
                motion = Fraction(halves[1 - accepted] - halves[accepted], 16)
                traces.append((exposure, motion))
                if verified:
                    accepted = 1 - accepted
                else:
                    self.assertEqual(halves[accepted], pack_exact(old))
            self.assertEqual(traces, [(taps, 60)] * 2)
            self.assertEqual(halves[accepted], pack_exact(current))

    def test_stage_only_discovery(self):
        for name in ("play", "seek", "request_skip_vote"):
            key = "Stage.cinema." + name
            row, = m7_api.search(key, "stage")
            self.assertEqual((row["namespace"], row["bit"], row["wasm"]), ("Stage.cinema", 16, False))
            self.assertFalse(list(m7_api.search(key, "sim")))
        self.assertFalse(list(m7_api.search("Stage.cinema.request_line_skip")))

    def test_fixed_skip_cutoffs_ignore_redraws_and_stage_polling(self):
        for target, vote in ((Binding(), Vote(1)), (Turn(), Vote(1, Turn(), kind="LineSkip"))):
            for redraws in ([], [8, 16, 24, 32], [33], [50] * 4):
                controls = Controls(Focus(target))
                rows = []
                # Third-millisecond units. Seal before a simultaneous edge.
                events = [(12, "skip"), (33, "skip"), (36, "up"), (100, "skip")]
                events += [(3 * ms, "frame") for ms in redraws]
                events += [(50 * c, "seal") for c in (1, 2, 3)]
                events.sort(key=lambda e: (e[0], e[1] != "seal"))
                for index, (_, event) in enumerate(events, 1):
                    if event == "seal":
                        rows.append(controls.seal())
                    else:
                        controls.event(index, event, ("request_line_skip", "request_skip_vote"))
                self.assertEqual(rows, [(vote,), (), (vote,)])

    def test_separate_registry_and_extension_credit(self):
        film, line = Vote(1), Vote(1, Turn(), kind="LineSkip")
        for vote, deadline, group_bytes, entry_bytes in (
                (film, None, 33, 26), (line, None, 29, 22), (line, 2**32, 37, 30)):
            wire, canonical = vote.encode(deadline)
            row = pack("<H", len(wire)) + wire
            group = pack("<II", 4 + len(row), 6) + row
            self.assertEqual((len(group), len(canonical)), (group_bytes, entry_bytes))
            self.assertEqual(canonical[6:], wire[3:])
        self.assertEqual(line.encode(2**32)[0][-8:], bytes.fromhex("0000000001000000"))
        self.assertNotEqual(film.encode()[0][0], line.encode()[0][0])
        self.assertTrue(33 <= 1536 - (1456 + 30 + 15) < 37)
        self.assertGreater(2 + len(film.encode()[0]) + len(line.encode()[0]), 42)
        for bad in (line._replace(kind=film.kind), film._replace(kind=line.kind),
                    line._replace(slot=2), film._replace(origin="HardwareNative")):
            with self.assertRaises(ValueError):
                bad.encode()

    def test_solo_skip_sources_keep_full_control_with_zero_row_sequence(self):
        log = {}
        for index, control in enumerate((41, 2**32 + 41)):
            film = Vote(0, Binding(played=5 + index))
            line = Vote(0, Turn(turn=9 + index), kind="LineSkip")
            for vote in (film, line):
                wire, canonical = vote.encode()
                self.assertIsNone(wire)
                key = vote.admit(log, control, 0)
                self.assertEqual(key, (10, 3, 0, "StageScript", vote.kind, control))
                self.assertEqual(log[key], (control, canonical))
                self.assertIsNone(vote.admit(log, control, 0))
                self.assertRaises(ValueError, vote.admit, log, control, 1)
                self.assertRaises(ValueError, vote._replace(slot=1).admit, log, control, 0)
                if index:
                    with self.assertRaisesRegex(ValueError, "conflicting retry"):
                        vote.admit(log, 41, 0)  # changed occurrence at the earlier control
        self.assertEqual(len(log), 4)

    def test_coop_skip_sources_use_checked_epoch_sequence(self):
        log = {}
        first, base = 2**32 + 5, 300
        coop = first, base
        control = 2**32 + 41
        for vote in (Vote(1), Vote(1, Turn(), kind="LineSkip")):
            key = vote.admit(log, control, 336, coop=coop)
            self.assertEqual(key, (10, 3, 1, "StageScript", vote.kind, 336))
            self.assertIsNone(vote.admit(log, control, 336, coop=coop))
            self.assertRaises(ValueError, vote.admit, log, control + 1, 336, coop=coop)
            for invalid in (0, 2**32):  # neither wrapping nor widening the row is legal
                self.assertRaises(ValueError, vote.admit, log, control, invalid, coop=(first, 2**32 - 36))
            with self.assertRaisesRegex(ValueError, "conflicting retry"):
                if vote.kind == "LineSkip":
                    vote.admit(log, control, 336, coop=coop, deadline=2**32)
                else:
                    vote._replace(binding=Binding(cast=20)).admit(log, control, 336, coop=coop)
            self.assertEqual(log[key], (control, vote.encode()[1]))
        self.assertEqual(len(log), 2)

    def test_exclusive_direct_callback_or_mapped_edge(self):
        film, line = "request_skip_vote", "request_line_skip"
        for source in ("Space", "SkipLine", "timeline_marker", "frame", "ui", "skip"):
            controls = Controls()
            controls.event(1, source, (film, film, line))
            controls.event(1, "ui", (film,))  # replay of same activation
            self.assertEqual(controls.seal(), (Vote(1),) if source in ("ui", "skip") else ())
            self.assertEqual(controls.seal(), ())
        controls = Controls(Focus(Turn()))
        controls.event(1, "ui", (film, line))
        controls.event(2, "ui")  # expires at callback return
        controls.event(3, "frame", (line,))
        self.assertEqual(controls.seal(), ())
        controls.event(4, "ui", (line, film))
        self.assertEqual(controls.seal(), (Vote(1, Turn(), kind="LineSkip"),))
        controls.event(5, "ui", (line,))
        controls.event(6, "skip")
        controls.event(7, "up")
        controls.event(8, "skip")
        self.assertEqual(controls.pending[0], "skip")
        self.assertEqual(controls.seal(), (Vote(1, Turn(), kind="LineSkip"),))
        self.assertEqual(controls.seal(), ())

    def test_focus_drift_and_rejection_never_fall_through(self):
        for focus in (Focus(None), Focus(enabled=False), Focus(Turn(), enabled=False)):
            controls = Controls(focus)
            controls.event(1, "skip")
            controls.event(2, "ui", (focus.operation,))
            self.assertEqual(controls.seal(), ())
        for change in (dict(slot=3), dict(device=8), dict(mapping=7), dict(revision=5),
                       dict(target=Binding(played=6)), dict(target=Binding(cast=20)),
                       dict(target=Turn()), dict(target=None), dict(enabled=False)):
            controls = Controls()
            controls.event(1, "skip")
            controls.change(Focus(**change))
            controls.change(Focus())
            controls.event(2, "skip")  # held through return
            self.assertEqual(controls.seal(), ())
            controls.event(3, "up")
            controls.event(4, "skip")
            self.assertEqual(controls.seal(credit=False), ())
            self.assertEqual(controls.seal(), ())
            controls.event(5, "up")
            controls.event(6, "skip")
            sealed = controls.seal()
            controls.change(Focus(**change))
            self.assertEqual(sealed, (Vote(1),))
        controls = Controls(Focus(Turn()))
        controls.event(1, "ui", ("request_line_skip",))
        controls.change(Focus(Turn(turn=10)))
        self.assertEqual(controls.seal(), ())

    def test_solo_freeze_and_live_photo_focus(self):
        for live in (False, True):
            controls = Controls(Focus(slot=1 if live else 0), live=live)
            controls.local(enter=True, back=True)
            self.assertFalse(controls.photo)
            controls.event(1, "skip")
            controls.local(enter=True)
            controls.event(2, "up")
            controls.event(3, "skip")
            self.assertEqual(controls.seal(), () if live else None)
            controls.local(back=True)
            controls.event(4, "skip")
            self.assertEqual(controls.seal(), ())
            controls.event(5, "up")
            controls.event(6, "skip")
            self.assertEqual(controls.seal(), (Vote(1 if live else 0),))

    def test_local_seek_between_votes_invalidates_only_local_targets(self):
        for activated in (False, True):
            shared = Run(roster=(0, 1)).settle(Vote(0))
            view = Media(shared.binding)
            issue = view.scene.epoch, view.scene.interval
            request = view.scene.enqueue("set_scene_tempo", (10, 3, 4, 1), issue)
            if activated:
                view.scene.drain(request, (4, 21))
            view.seek()
            view.complete(1, "old")
            self.assertEqual((view.generation, view.scene.epoch, view.markers), (2, 12, []))
            self.assertEqual(view.scene.dispatch(request), (21 if activated else "stale_handle", None))
            self.assertEqual(view.scene.enqueue("stop_scene", (10, 3, 5, 1), issue), "stale_handle")
            self.assertEqual((view.binding, shared.mask, shared.held), (Binding(), 1, 9))
            confirmed = shared.settle(Vote(1, view.binding))
            self.assertTrue(confirmed.skipped)
            view.release(confirmed)
            view.release(confirmed)
            view.complete(2, "late")
            self.assertEqual((view.binding, view.generation, view.scene.epoch, view.markers),
                             (None, 3, 13, []))

    def test_steps_paid_carries_and_replay(self):
        def trace(skip, intervals, seek=False):
            actual = {c: Control() for c in range(1, 11)}
            if skip:
                actual[1] = Control(vote=(Vote(0),))
            pump = Pump(Run())
            view = Media(Binding())
            if seek:
                view.seek()
                view.complete(1, "stale")
            before = view.generation
            self.assertEqual(pump.run(0, actual, 10), [])
            batches = []
            for dt in intervals:
                start = len(pump.released)
                batches.append(len(pump.run(dt, actual, 10)))
                for _, state in pump.released[start:]:
                    view.release(state)
            view.complete(before, "late")
            if skip:
                self.assertEqual((view.generation, view.markers), (before + 1, []))
            digest = bytes(32)
            digests, steps = [], []
            for control, state in pump.released:
                # Canonical for this fixture of tuples and scalars only.
                digest = hashlib.sha256(digest + repr((control, state)).encode()).digest()
                digests.append(digest)
                steps.append((state.clock, state.world, state.events))
            return batches, digests, steps

        bursts = [150_000_000, 0, 0, 16_666_667]
        batches, hashes, steps = trace(True, bursts, seek=True)
        self.assertEqual(batches, [4, 4, 1, 1])
        _, replay, replay_steps = trace(True, [16_666_667] * 10)
        self.assertEqual((hashes, steps), (replay, replay_steps))
        _, watched, watched_steps = trace(False, bursts)
        self.assertNotEqual(hashes, watched)
        self.assertEqual(steps, watched_steps)
        self.assertEqual([clock.position for clock, _, _ in steps], [0] * 9 + [1])
        self.assertEqual(steps[-1][1:], (6000, ((1, "start"), (5, "middle"), (9, "end"), (9, "reward"))))

    def test_real_waits_for_first_gameplay_step(self):
        opening = Run(held=0, real=3, clock=State(rate=1, phase=19))
        skip = Control(vote=(Vote(0),), rate_change=0)
        pump = Pump(opening)
        self.assertEqual(pump.run(16_666_667, {1: skip}, 0), [])
        self.assertEqual(pump.run(0, {1: skip}, 1), [1])
        closed = pump.released[0][1]
        self.assertEqual((closed.real, closed.clock, closed.events), (0, State(0, 19), ()))
        resumed = closed.apply(Control(rate_change=1))
        self.assertEqual((resumed.clock, resumed.events), (State(1, 19), ()))
        after = resumed.apply(Control())
        self.assertEqual(after.events, ((1, "end"), (1, "reward")))
        self.assertEqual(after.apply(Control()).events, after.events)
        watched = opening
        for _ in range(3):
            watched = watched.apply(Control())
            self.assertEqual((watched.clock, watched.events), (opening.clock, ()))
        played = watched.apply(Control())
        self.assertEqual((played.clock, played.events), (after.clock, after.events))

    def test_vote_identity_and_host_departure(self):
        run = Run(roster=(0, 1, 3), policy="Majority")
        partial = run.settle(Vote(1))
        self.assertFalse(partial.skipped)
        for wrong in (Vote(1), Vote(2), Vote(3, kind="LineSkip"), Vote(3, origin="HardwareNative")):
            self.assertEqual(partial.settle(wrong), partial)
        for field in Binding._fields:
            stale = Binding()._replace(**{field: 99})
            self.assertEqual(partial.settle(Vote(3, stale)), partial)
        self.assertTrue(partial.settle(Vote(3)).skipped)
        self.assertEqual(partial.rebind(cast=20).mask, 0)
        migrated = partial.rebind(epoch=4)._replace(roster=(1, 3), host_slot=3)
        self.assertEqual(migrated.mask, 0)
        self.assertEqual(migrated.settle(Vote(3)), migrated)
        fresh = migrated.settle(Vote(3, migrated.binding))
        self.assertFalse(fresh.skipped)
        self.assertTrue(fresh.settle(Vote(1, migrated.binding)).skipped)
        host = migrated._replace(policy="HostOnly")
        guest = host.settle(Vote(1, host.binding))
        self.assertFalse(guest.skipped)
        self.assertEqual(guest.settle(Vote(0, host.binding)), guest)
        self.assertTrue(guest.settle(Vote(3, host.binding)).skipped)
        self.assertTrue(host.settle(Vote(3, host.binding)).skipped)
        swapped = host.rebind(epoch=5)._replace(host_slot=1)
        self.assertFalse(swapped.settle(Vote(3, swapped.binding)).skipped)
        self.assertTrue(swapped.settle(Vote(1, swapped.binding)).skipped)

    def test_move_and_paused_steps(self):
        move = Run(move_owner=0)
        self.assertEqual(move.settle(Vote(0)), move)
        controls = Controls(Focus(Turn(), slot=0), live=False)
        controls.event(1, "skip")
        opening = Run(clock=State(rate=0))
        line = controls.seal()
        self.assertEqual(line, (Vote(0, Turn(), kind="LineSkip"),))
        self.assertEqual(opening.apply(Control(vote=line)), opening)
        controls.change(Focus(slot=0))
        controls.event(2, "up")
        controls.event(3, "skip")
        paused = opening.apply(Control(vote=controls.seal(), rate_change=20))
        self.assertTrue(paused.skipped)
        self.assertEqual((paused.held, paused.events), (9, ()))
        self.assertEqual(paused.apply(Control()).held, 8)
        next_view = Media(Binding(played=6))
        next_view.release(paused)
        self.assertEqual(next_view.generation, 1)


if __name__ == "__main__":
    unittest.main()
