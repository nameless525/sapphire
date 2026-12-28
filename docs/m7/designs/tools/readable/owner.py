"""Replay the two visual signals against three distinct first-person views.

Trusted fixture inputs are owner-certified runs of identical supported poses
and sensing coverage. Every run has confirmed simulation edges. A missing
proof or a stale branch blocks replay. A known interruption only breaks the
current read. No authoring result or predicted control enters this module.
"""
from dataclasses import dataclass, replace
from fractions import Fraction
from itertools import product

if "." in __package__:
    from ..test_m7_handoff import ACTOR, read_actions
    from ..test_m7_lean_focus import capture
    from .. import test_m7_wcs as field
    from ..valley import rescue
    from ..valley.fixtures import flag, integer
else:
    from test_m7_handoff import ACTOR, read_actions
    from test_m7_lean_focus import capture
    import test_m7_wcs as field
    from valley import rescue
    from valley.fixtures import flag, integer
from .reference import CASE, Panel, Scene, eye, span

# Actor, bound slot and local Z translation from each station's center.
# Kit reads Ren's crossing sign. Sela and Oren read Kit's raised board.
KIT, SELA, OREN = 2, 4, 8
READERS = {KIT: (81, 2, 0), SELA: (82, 1, -400), OREN: (83, 3, 400)}
RELAY = Scene(60, 12, 160, 160, Panel(1650, 2000, 60, 60),
              ((8000, Panel(1650, 2000, 100, 120)),))
SAMPLES = frozenset((7, i) for i in range(3))  # Realm 7, row zero of the 32² window
RELAY_SAMPLES = frozenset((7, 32+i) for i in range(3))  # Same realm, next row
CLEAR = field.Effect(field.SMOKE, tuple((cell, 0) for cell in sorted(SAMPLES)))
RELAY_CLEAR = field.Effect(field.SMOKE, tuple((cell, 0) for cell in sorted(RELAY_SAMPLES)))


class Retry(ValueError):
    """Missing or invalidated backing. Rebuild the private replay."""


@dataclass(frozen=True)
class Cut:
    """Complete version equality required across reads and the route check.

    The local branch serial changes on rewind. Owner generations cover Ren,
    Kit, Sela and Oren. A version pins the full input history for both beats.
    """
    branch: int = 47
    epoch: int = 1
    generations: tuple = (5, 12, 1, 1)
    optics: int = 9
    lamp: int = 4
    field: int = 11
    clip: int = 7

    def __post_init__(self):
        if type(self.generations) is not tuple or len(self.generations) != 4:
            raise ValueError("actor lifetimes")
        for v in self.generations:
            integer("generation", v, 1, 2**32 - 1)
        for v in (self.branch, self.epoch, self.optics, self.lamp, self.field, self.clip):
            integer("owner revision", v, 1, 2**64 - 1)


def packet(cut, levels):
    """Use the PX1 input mapper, then bind each native row to its owner."""
    if type(levels) is not dict or any(type(key) is not int or key not in READERS for key in levels):
        raise ValueError("reader")
    rows = []
    for reader, (actor, slot, _) in READERS.items():
        if reader in levels:
            mapped = capture(levels[reader])
            if mapped != b"\0":
                generation = cut.generations[reader.bit_length() - 1]
                rows.append(ACTOR.pack(actor, generation, slot, *ACTOR.unpack(mapped[1:])[3:]))
    return bytes([len(rows)]) + b"".join(rows)


@dataclass(frozen=True)
class Run:
    """Through 'end' exclusively. The last pose includes the terminal knot."""
    end: int
    actions: bytes
    smoke: field.Effect = CLEAR
    lamp_q16: int = 65535
    attending: int = 14
    frozen: int = 0
    confirmed: bool = True
    carry: bool = True

    def controls(self, cut, audience):
        if not flag("confirmation", self.confirmed) or not flag("carry", self.carry):
            raise Retry("unconfirmed game interval")
        integer("attendance", self.attending, 0, 15)
        integer("frozen", self.frozen, 0, 15)
        integer("lamp power", self.lamp_q16, 0, 65535)
        if type(self.actions) is not bytes:
            raise ValueError("TickActions v2")
        owners = {actor: (cut.generations[bit.bit_length()-1], slot)
                  for bit, (actor, slot, _) in READERS.items() if bit & audience}
        controls = {actor: 0 for actor in owners}
        for actor, _, _, origin, buttons, x, z, q in read_actions(self.actions, owners):
            if origin or buttons or x or z:
                raise Retry("fixture requires a held, standing view")
            controls[actor] = q
        return controls


@dataclass(frozen=True)
class Signal:
    """Real sign occurrence backed by the optical and action history."""
    cut: Cut
    beat: int
    occurrence: int
    root: int
    weak: int
    room: Scene
    gear_milli: tuple
    runs: tuple


def opening(weak, *, cut=Cut(), lean=47, gear=(0, 0, 0), rails=230):
    """Illustrative inputs. The same actions are chosen on both hidden tides."""
    integer("lean_q8", lean, -127, 127)
    first = Run(60, packet(cut, {KIT: lean / 127}))
    second = Run(60, packet(cut, {SELA: 40 / 127, OREN: -40 / 127}), smoke=RELAY_CLEAR)
    return (Signal(cut, -1, 81, 81, weak, CASE._replace(right=rails), gear, (first,)),
            Signal(cut, 0, 82, 81, weak, RELAY, (0, 0), (second,)))


def local(room, shift):
    def moved(panel):
        return panel._replace(z=panel.z - shift)
    return room._replace(board=moved(room.board),
                         slits=tuple((x, moved(p)) for x, p in room.slits))


def backed(signal, cut, audience):
    if type(signal) is not Signal or type(signal.cut) is not Cut or signal.cut != cut:
        raise Retry("replaced owner cut")
    integer("beat", signal.beat, -1, 0)
    integer("weak ramp", signal.weak, rescue.WEST, rescue.EAST)
    for k in (signal.occurrence, signal.root):
        integer("occurrence", k, 1, 2**64 - 1)
    room = signal.room
    if (type(room) is not Scene or type(room.board) is not Panel
            or type(room.slits) is not tuple or any(
                type(row) is not tuple or len(row) != 2 or type(row[1]) is not Panel
                for row in room.slits)):
        raise ValueError("room")
    integer("rail", room.right, 0, 65535)
    # Restrict the visual experiment to the two proved sight corridors.
    expected = CASE._replace(right=room.right) if audience == KIT else RELAY
    if (room != expected or any(type(n) is not int for n in (*room[:4], *room.board))
            or any(type(n) is not int for x, p in room.slits for n in (x, *p))):
        raise Retry("unproved room or trajectory")
    if type(signal.gear_milli) is not tuple or len(signal.gear_milli) != 1 + len(room.slits):
        raise ValueError("gear profile")
    if type(signal.runs) is not tuple or not 1 <= len(signal.runs) <= room.horizon:
        raise Retry("missing sensing history")
    return tuple(Fraction(integer("gear play", v, -1000, 1000), 1000)
                 for v in signal.gear_milli)


def lit(room, power):
    # Co-mounted, at x=9900, centered laterally and 200 mm above the board.
    # All slits are behind the emitter. A 300 mm radius covers all corners.
    distance2 = 100**2 + (200 + room.board.hy)**2 + room.board.hz**2
    strength = power * max(0, 300**2 - distance2) // 300**2
    return min(65536, 3277 + strength) >= 8192  # authored Q16 night visibility


def optical(smoke, audience=KIT):
    if type(smoke) is not field.Effect or smoke.mask != field.SMOKE:
        raise Retry("optical or ambient support missing")
    cells = SAMPLES if audience == KIT else RELAY_SAMPLES
    if set(dict(smoke.samples)) != cells:
        raise Retry("unprepared FD1 corridor")
    for _, value in smoke.samples:
        integer("FD1 density", value, -128, 127)
    return field.clear_corridor(smoke, cells)


def cone(room, q, shift, gear):
    # +X focal gaze. Convex cone and range ball, board affine in t,Y,Z.
    # Checking the eight vertices covers the whole moving board.
    marker = room.board
    viewer_z = eye(q, room) + shift
    for t, sy, sz in product((0, room.horizon), (-1, 1), (-1, 1)):
        dy = marker.y + marker.vy*t + gear[0]*marker.gy + sy*marker.hy - 1650
        z = marker.z + marker.vz*t + gear[0]*marker.gz + sz*marker.hz
        if not 0 < z < 4000 or not 0 < viewer_z < 4000:
            raise Retry("off the certified smoke row")
        r2 = 8000**2 + dy**2 + (z - viewer_z)**2
        if r2 > 20000**2 or (8000 * 16384)**2 < 11585**2 * r2:
            return False
    return True


def intersect(window, start, stop, room):
    """Return an exact closed dwell inside the accepted interval, if any."""
    if window is None:
        return None
    a, b, left_closed, right_closed = window
    lo, hi = max(a, start), min(b, stop)
    if hi - lo < room.dwell:
        return None
    if hi - lo == room.dwell:
        if (lo == a and not left_closed) or (hi == b and not right_closed):
            return None
        if hi == stop and stop < room.horizon:
            return None
    begin = Fraction(lo + hi - room.dwell, 2)
    return begin, begin + room.dwell


def observe(signal, cut, audience):
    """Return first successful runs by reader. Never sum partial glimpses.

    The recorded control is the first byte of the run. Later bytes can
    differ only if they put the eye in exactly the same physical place.
    """
    if type(audience) is not int or audience not in (KIT, SELA | OREN):
        raise ValueError("audience")
    gear = backed(signal, cut, audience)
    room = signal.room
    runs = {bit: [] for bit in READERS if bit & audience}
    at = 0
    for item in signal.runs:
        if type(item) is not Run:
            raise ValueError("sensing history")
        end = integer("run end", item.end, at + 1, room.horizon)
        inputs = item.controls(cut, audience)
        clear = optical(item.smoke, audience) and lit(room, item.lamp_q16)
        for bit, spans in runs.items():
            if not clear or not (bit & item.attending & ~item.frozen):
                continue
            q = inputs[READERS[bit][0]]
            start = at
            if spans and spans[-1][1] == at and eye(spans[-1][2], room) == eye(q, room):
                start, _, q = spans.pop()
            spans.append((start, end, q))
        at = end
    if at != room.horizon:
        raise Retry("incomplete sensing history")
    receipts = {}
    for reader, entries in runs.items():
        shift = READERS[reader][2]
        for start, end, q in entries:
            if not cone(room, q, shift, gear):
                continue
            stamp = intersect(span(local(room, shift), q, gear), start, end, room)
            if stamp is not None:
                receipts[reader] = (q, *stamp)
                break
    return receipts


def replay(worlds, *, cut=Cut(), notice=rescue.Notice(), shift=rescue.Shift(),
           stair=False, light=True, heard_at=1):
    """Two trusted synthetic branches. Do not infer a ramp from silence."""
    if type(cut) is not Cut or type(shift) is not rescue.Shift or type(notice) is not rescue.Notice:
        raise ValueError("route owners")
    if type(worlds) is not tuple or len(worlds) != 2 or cut.epoch != shift.epoch:
        raise Retry("missing tide or assignment")
    if notice.keeper != "Kit" or (notice.sent, notice.repeated) != (-1, 0):
        raise Retry("changed keeper or chronology")
    first, second, current = notice.grants
    keeper = rescue.relay((KIT, SELA | OREN, 0, 0), 1, notice.live & ~notice.frozen[0],
                          first & second & current)
    forward = (keeper & notice.understood & KIT and notice.verified and notice.willing
               and notice.epochs == (cut.epoch,) * 3 and notice.parent == notice.root
               and notice.root != notice.forward)
    public = {}

    def same_actions(signal):
        # No selection of controls by hidden tide. Owner changes (smoke,
        # lighting etc.) can split runs without changing an input packet.
        runs = []
        for item in signal.runs:
            if runs and runs[-1][0] == item.actions:
                runs.pop()
            runs.append((item.actions, item.end))
        post = signal.room, runs
        if public.setdefault(signal.beat, post) != post:
            raise Retry("cannot branch the held input on a hidden tide")

    common = KIT | SELA | OREN
    logs = []
    for weak, pair in zip((rescue.WEST, rescue.EAST), worlds):
        if type(pair) is not tuple or len(pair) != 2:
            raise Retry("missing signal")
        sign, raised = pair
        received = observe(sign, cut, KIT)
        if (sign.beat, sign.occurrence, sign.root, sign.weak) != (-1, notice.root, notice.root, weak):
            raise Retry("wrong survey occurrence")
        same_actions(sign)
        if KIT in received and forward:
            recipients = observe(raised, cut, SELA | OREN)
            if (raised.beat, raised.occurrence, raised.root, raised.weak) != (
                    0, notice.forward, notice.parent, weak):
                raise Retry("wrong relay occurrence")
            same_actions(raised)
            received.update(recipients)
        common &= sum(received)
        logs.append(received)
    # The rescue oracle applies meaning, consent, relay, disclosure and
    # staffing checks. Ignore any readable bits supplied by a caller.
    earned = replace(notice, readable=common)
    plan = rescue.watch(channel="visual", notice=earned, shift=shift,
                        light=light, stair=stair, heard_at=heard_at)
    return tuple(logs), plan
