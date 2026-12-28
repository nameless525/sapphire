"""D35/D40/D41 reference vectors for mapped rally and project presses."""
from dataclasses import dataclass, replace
from pathlib import Path
import struct
import sys
import unittest

if __package__:
    from . import m7_api, test_m7_coop as codec
    from .test_m7_handoff import Reader, require
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api, test_m7_coop as codec
    from test_m7_handoff import Reader, require


# Sparse two-player roster. Only slot 2 can send rally. The command tag,
# distinct from the primary motion origin, fixes the slot and script source.
SLOT, TAG, CANONICAL = 2, 42, 0x142
RUN, EPOCH, BASE, LEAD = 17, 6, 300, 17
GROUP = 6
CONTROL = LEAD + 4 * GROUP
OWNER = (70, 81, 12)  # owner generation, primary actor, birth
VARIANTS = ("here", "wait")
PENDING = struct.Struct("<4Q3IHBB")
EMPTY = bytes(PENDING.size)
PERIOD = 50  # native clock in thirds of a millisecond, 60 Hz
RALLY = ("send_coop_action", "rally", "here")
WHISTLE = ("project_action", "whistle")
PROJECT_TAG, PROJECT_KEY = 52, 7
ROUTES = {RALLY: (TAG, 0, 0), WHISTLE: (PROJECT_TAG, PROJECT_KEY, 0)}
CONTEXTS = {"play": "Exploration"}
ISOLATED_BYTES = struct.calcsize("<IIHBHBB")  # lengths, group, tag, key and variant


@dataclass(frozen=True)
class Wire:
    source: bytes
    reliable: bytes


def extension(*entries, mask=1, number=GROUP):
    # A single source and matching reliable record. With no motion or
    # native buttons, nine zero residuals require kind 1 (strict saving).
    source = struct.pack("<BIBB5x", 1, number, 0, mask) + codec.encode(bytes(9))
    lists = b"".join(struct.pack("<H", len(entry)) + entry for entry in entries)
    return Wire(source, struct.pack("<II", 4 + len(lists), number) + lists if lists else b"")


def group(variant=0, mask=1, number=GROUP):
    entry = struct.pack("<B H BB", TAG, 2, 0, variant)
    return extension(*([entry] * bin(mask).count("1")), mask=mask, number=number)


def decode(wire, number):
    """Expected live group, neutral primary, at most one script action per row."""
    require(type(number) is int and 0 <= number < 2**32 and type(wire) is Wire
            and type(wire.source) is bytes and type(wire.reliable) is bytes, "source group")
    source = Reader(wire.source)
    require(source.word(1) == 1 and source.word(4) == number and source.word(1) == 0,
            "source group")
    mask = source.word(1)
    require(mask < 16 and source.word(5) == 0 and codec.decode(source.take(5)) == [0] * 9,
            "row mask or motion")
    source.end()
    if not mask:
        require(not wire.reliable, "unsolicited extension")
        return []
    reader = Reader(wire.reliable)
    require(reader.word(4) == len(wire.reliable) - 4 and reader.word(4) == number, "group")
    rows = []
    for i in range(4):
        if mask & (1 << i):
            require(reader.word(2) == 5, "one script action per row")
            tag = reader.word(1)
            require(reader.word(2) == 2, "typed entry")
            rows.append((i, tag, reader.take(2)))
    reader.end()
    return rows


def fits(rpc_used, extras, separate_returns):
    """One otherwise empty group, changing buttons, no transient credit."""
    if (type(separate_returns) is not bool
            or not all(type(value) is int and value >= 0 for value in (rpc_used, extras))):
        return False
    steady = 1456 + 2 * 15 + 15 * separate_returns
    return rpc_used + ISOLATED_BYTES <= 128 and steady + extras + ISOLATED_BYTES <= 1536


class Local:
    """One mapped route per fixture. The separate UI request always sends rally."""
    def __init__(self, sample=4 * GROUP, route=RALLY):
        require(route in ROUTES, "unsigned route")
        self.route = route
        self.binding, self.locale, self.revision = "X", "en", 1
        self.held = set()
        self.edges = []
        self.activation = self.submission = None
        self.refusals = []
        self.context = CONTEXTS["play"]
        self.owner, self.focus, self.mask = SLOT, self.context, 0x222
        self.device, self.occurrence, self.epoch = 1, 1, EPOCH
        self.consumers = {("Exploration", "Shift"): "dodge", ("Exploration", "Enter"): "button",
                          ("Exploration", "Esc"): "cancel"}
        self.next_sample = sample
        self.unsealed = set()

    def invalidate(self, **changes):
        # Normalize the cooked context before validating the complete edit.
        if (self.context, changes.get("binding")) in self.consumers:
            raise ValueError("source already consumed")
        require(changes.get("route", self.route) in ROUTES, "unsigned route")
        if "held" in changes:
            # Baseline reports can be recycled immediately after publication.
            changes["held"] = set(changes["held"])
        # Serialize this publication with raw reports before admitting the next
        # sequence number. Even A -> B -> A invalidates every outgoing lease.
        self.revision += 1
        self.edges.clear()
        self.activation = self.submission = None
        for field, value in changes.items():
            setattr(self, field, value)

    def prompt(self):
        if not self.binding:
            return None, {"en": "Unbound", "fr": "Non attribué"}[self.locale]
        return self.binding, {"en": "Button ", "fr": "Bouton "}[self.locale] + self.binding

    def allowed(self, focus, mask):
        return (type(self.owner) is int and self.owner == SLOT and self.focus == focus
                and type(self.mask) is int and self.mask >= 0 and self.mask & mask == mask)

    def report(self, button, pressed, *, fresh=True):
        if not pressed:
            self.held.discard(button)
            return
        rising = button not in self.held
        self.held.add(button)
        if rising and fresh and button == self.binding and self.allowed(self.context, 0x2):
            self.edges.append((self.revision, self.route, self.context, 0x2))

    def activate_ui(self, when):
        # Private native hit on an enabled button of the accepted layout.
        if not self.allowed("panel", 0x222):
            return "so6_denied"
        if self.activation and when >= self.activation[0] + 4 * PERIOD:
            self.activation = None
        if self.activation or self.submission:
            return "cmd_ring_full"
        self.activation = (when, self.revision, RALLY)

    def frame(self, when, *requests, finished=None, fault=False):
        if self.activation and when < self.activation[0]:
            # An older redraw cannot consume or submit a later gesture.
            return None, ["stale_handle"] * len(requests)
        activation, self.activation = self.activation, None
        if activation and when >= activation[0] + 4 * PERIOD:
            activation = None
        key = "rally_button" if activation else None
        results = []
        for request in requests:
            attempt, activation = activation, None
            if not attempt or attempt[1:] != (self.revision, request):
                results.append("stale_handle")
                continue
            results.append(None)
            target = (when // PERIOD + 1) * PERIOD
            deadline = min(target, attempt[0] + 4 * PERIOD)
            if not fault and (finished is None or when <= finished < deadline):
                self.submission = target, self.revision
        return key, results

    def capture(self, cutoff=PERIOD, *, issued=True, links=((0, 0, False),)):
        # At cutoff the caller has published exactly reports with time < cutoff.
        sample = self.next_sample
        require(type(issued) is bool and type(sample) is int and sample >= 0, "capture clock")
        if issued:
            # Reserve all four sequences, including startup priming, before
            # advancing even a neutral row or consuming a mapped press.
            require(BASE + LEAD + (sample | 3) < 2**32, "group rollover")
            self.next_sample += 1
        edges, self.edges = self.edges, []
        if self.submission and self.submission[0] <= cutoff:
            target, revision = self.submission
            self.submission = None
            if target == cutoff:
                edges.append((revision, RALLY, "panel", 0x222))
        if not edges:
            return None
        self.refusals.extend(["busy"] * (len(edges) - 1))
        # Co-op requires credit from at least one destination, even on a one-pass drain.
        admitted = False
        if issued:
            for count, link in enumerate(links, 1):
                admitted = count <= 3 and fits(*link)
                if not admitted:
                    break
        if not admitted:
            self.refusals.append("cmd_ring_full")
            return None
        reservation = object(), edges[0], sample  # unique private lease
        self.unsealed.add(reservation)
        return reservation

    def seal(self, reservation):
        if reservation is None:
            return None
        if reservation not in self.unsealed:
            raise ValueError("no live reservation")
        self.unsealed.remove(reservation)
        _, (revision, route, focus, mask), sample = reservation
        if revision != self.revision or not self.allowed(focus, mask):
            self.refusals.append("stale_handle")
            return None
        number, row = divmod(sample, 4)
        tag, key, variant = ROUTES[route]
        entry = struct.pack("<BHBB", tag, 2, key, variant)
        return extension(entry, number=number, mask=1 << row)


def _typed_history(rows):
    # A numeric alias (e.g. float slot 2.0) must never hide a real retry.
    if type(rows) is not dict:
        raise ValueError("invalid retry map")
    types = (int, int, int, str, str, int)
    for k, saved in rows.items():
        if type(k) is not tuple or len(k) != len(types) or tuple(map(type, k)) != types:
            raise ValueError("invalid retry key")
        if (type(saved) is not tuple or len(saved) != 2 or type(saved[0]) is not int
                or type(saved[1]) is not bytes):
            raise ValueError("invalid retry row")
    return rows


class RetryLog:
    """Own one typed restore. Only rally and project admission append live rows."""
    __slots__ = ("_rows",)

    def __init__(self, rows):
        if type(rows) is not dict:
            raise ValueError("invalid retry map")
        self._rows = _typed_history(rows.copy())


def _retry_index(log):
    # A caller-owned raw dict counts as a new import every time. Keep
    # RetryLog across dispatches to avoid rescanning historical rows.
    return log._rows if type(log) is RetryLog else _typed_history(log)


def receive(wire, log, *, sender=SLOT, granted=True, channel=(RUN, EPOCH)):
    """One rally in the expected live group."""
    if (type(sender) is not int or sender != SLOT or granted is not True
            or type(channel) is not tuple or len(channel) != 2
            or any(type(n) is not int for n in channel) or channel != (RUN, EPOCH)
            or type(wire) is not Wire or type(wire.reliable) is not bytes
            or len(wire.reliable) != ISOLATED_BYTES):
        raise ValueError("unauthorized sender or bad size")
    (offset, tag, payload), = decode(wire, GROUP)
    action, variant = payload
    if tag != TAG or action != 0 or variant >= len(VARIANTS):
        raise ValueError("malformed command")
    control = CONTROL + offset
    sequence = BASE + control  # epoch starts at zero, including neutral prefix
    identity = RUN, EPOCH, sender, "StageScript", "coop", sequence
    row = control, struct.pack("<HIBB", CANONICAL, len(payload), action, variant)
    log = _retry_index(log)
    if identity in log:
        if log[identity] != row:
            raise ValueError("conflicting retry")
        return None
    log[identity] = row
    return PENDING.pack(RUN, EPOCH, control, *OWNER, sequence, CANONICAL, action, variant)


@dataclass(frozen=True)
class State:
    control: int = CONTROL - 1
    remainder: int = 18
    rate: int = 20
    pending: bytes = EMPTY
    calls: tuple = ()
    outcomes: tuple = ()

    def step(self, entry=None, *, new_rate=None, agreed=True, owner=OWNER, listener=True):
        rates = (self.rate,) if new_rate is None else (self.rate, new_rate)
        if (type(self.control) is not int or not 0 <= self.control < (1 << 64) - 1
                or type(self.remainder) is not int or not 0 <= self.remainder < 20
                or not all(type(rate) is int and rate in (0, 1, 20) for rate in rates)):
            raise ValueError("invalid control clock")
        require(type(agreed) is bool and type(listener) is bool, "invalid delivery flags")
        require(owner is None or (type(owner) is tuple and len(owner) == 3 and owner[1] != 0
                                  and all(type(n) is int and 0 <= n < 1 << bits
                                          for n, bits in zip(owner, (64, 32, 32)))),
                "invalid current owner")
        require(type(self.pending) is bytes and len(self.pending) == PENDING.size, "invalid saved binding")
        if not agreed and (entry is not None or self.pending != EMPTY or self.rate != 20 or new_rate is not None):
            raise BlockingIOError("complete prefix required")
        carry, remainder = divmod(self.remainder + self.rate, 20)
        pending, calls, outcomes = self.pending, self.calls, self.outcomes
        for record, fresh in ((entry, True), (pending, False)):
            if fresh:
                if record is None:
                    continue
                require(type(record) is bytes and len(record) == PENDING.size, "invalid saved binding")
            elif record == EMPTY:
                continue
            run, epoch, c, generation, actor, birth, seq, tag, key, variant = PENDING.unpack(record)
            valid_time = c == self.control if fresh else c < self.control
            if (not valid_time or c < LEAD or BASE + LEAD + ((c - LEAD) | 3) >= 2**32
                    or variant >= len(VARIANTS)
                    or (generation, actor, birth) != OWNER
                    or (run, epoch, seq, tag, key) != (RUN, EPOCH, BASE + c, CANONICAL, 0)):
                raise ValueError("invalid saved binding")
        if entry is not None:
            if pending != EMPTY:
                outcomes += ("busy",)
            else:
                pending = entry
        if pending != EMPTY:
            generation, actor, birth = PENDING.unpack(pending)[3:6]
            variant = pending[-1]
            if (generation, actor, birth) != owner or (carry and not listener):
                outcomes += ("cancelled",)
                pending = EMPTY
            elif carry:
                calls += ((SLOT, "rally", VARIANTS[variant]),)
                outcomes += ("delivered",)
                pending = EMPTY
        rate = self.rate if new_rate is None else new_rate
        return State(self.control + 1, remainder, rate, pending, calls, outcomes)


class CoopActions(unittest.TestCase):
    def test_reused_device_buffer_cannot_rearm_a_held_press(self):
        for route in (RALLY, WHISTLE):
            local = Local(route=route)
            baseline = {"X"}
            local.invalidate(held=baseline)
            baseline.clear()
            local.report("X", True)
            self.assertIsNone(local.capture())
            local.report("X", False)
            local.report("X", True)
            tag, key, variant = ROUTES[route]
            self.assertEqual(decode(local.seal(local.capture()), GROUP),
                             [(1, tag, bytes([key, variant]))])

    def test_fixture_matches_panel_and_mapped_declarations(self):
        op, key, variant = RALLY
        descriptor = m7_api.estimate_grants([f"Stage.input.bind_action({op})"], "stage")
        self.assertEqual(descriptor["namespace_mask"], "0x00000002")
        self.assertFalse(descriptor["subscriptions"])
        self.assertEqual(descriptor["contexts"][0]["declaration"],
                         f'Stage.input.bind_action("rally_here", {{op = "{op}", key = "{key}", variant = "{variant}"}})')
        panel, = [source for source in m7_api.examples() if 'frame.activation ~= "rally_button"' in source]
        self.assertIn("Stage.events.frame_ui(function(frame: StageUiFrame)", panel)
        self.assertIn(f'Stage.input.{op}("{key}", "{variant}")', panel)
        stage = m7_api.estimate_grants(["Stage.events.frame_ui", f"Stage.input.{op}"], "stage")
        self.assertEqual(stage["namespace_mask"], "0x00000222")
        self.assertEqual(stage["stage_event_mask"], "0x0000000000000002")
        sim = m7_api.estimate_grants(["Events.coop_action_rpc"], "sim")
        self.assertEqual(sim["namespace_mask"], "0x0A008000")
        self.assertEqual(sim["subscriptions"][0]["producer"]["module"], "Coop")

    def test_same_pad_and_locale_without_release(self):
        local = Local()
        self.assertEqual(local.prompt(), ("X", "Button X"))
        local.report("Y", True)  # new binding already held
        local.report("X", True)
        reserved = local.capture()
        self.assertIsNotNone(reserved)
        local.invalidate(binding="Y")
        self.assertIsNone(local.seal(reserved))
        self.assertEqual(local.refusals, ["stale_handle"])
        self.assertEqual(local.prompt(), ("Y", "Button Y"))
        local.locale = "fr"
        self.assertEqual(local.prompt(), ("Y", "Bouton Y"))
        local.report("Y", True)
        self.assertIsNone(local.capture())
        local.report("Y", False)
        local.report("Y", True)
        self.assertEqual(local.seal(local.capture()), group(mask=4))
        local.invalidate(binding=None)
        self.assertEqual(local.prompt(), (None, "Non attribué"))

    def test_exclusive_cutoff_ignores_redraw_schedule(self):
        def trace(press, redraws):
            local = Local()
            local.mask = 0x2  # no Stage VM, events or UI authority
            rows = []
            # Deadline sorts before a report at exactly the same timestamp.
            timeline = [(i * PERIOD, 0) for i in range(1, 5)]
            timeline += [(press, 1), (press + 3, 2)]  # 1 ms tap
            timeline += [(t, 3) for t in redraws]
            for when, kind in sorted(timeline):
                if kind == 0:
                    rows.append(local.seal(local.capture(when)))
                elif kind == 3:
                    self.assertEqual(local.frame(when, RALLY), (None, ["stale_handle"]))
                else:
                    local.report("X", kind == 1)
            return rows

        for schedule in ([8 * 3], [33 * 3], [], range(120)):
            self.assertEqual(trace(4 * 3, schedule), [group(), None, None, None])
            self.assertEqual(trace(PERIOD, schedule), [None, group(mask=2), None, None])

    def test_no_retroactive_rebind_or_duplicate_consumer(self):
        local = Local()
        local.report("K", True)
        local.report("K", False)
        local.invalidate(binding="K")
        self.assertIsNone(local.capture())
        for reserved in ("Shift", "Enter", "Esc"):
            with self.assertRaisesRegex(ValueError, "already consumed"):
                local.invalidate(binding=reserved)
        self.assertEqual(local.binding, "K")
        for _ in range(2):
            local.report("K", True)
            local.report("K", False)
        self.assertEqual(local.seal(local.capture()), group(mask=2))
        self.assertEqual(local.refusals, ["busy"])
        self.assertIsNone(local.capture())

    def test_play_normalizes_before_conflict_check_and_restore(self):
        local = Local(route=WHISTLE)
        self.assertEqual(local.context, "Exploration")
        local.consumers[("Exploration", "Y")] = "rally_here"
        local.report("X", True)
        lease = local.capture()
        # A failed profile restore must leave the live lease untouched.
        with self.assertRaisesRegex(ValueError, "already consumed"):
            local.invalidate(binding="Y", held={"Y"})
        self.assertEqual((local.binding, local.held, local.revision), ("X", {"X"}, 1))
        self.assertEqual(decode(local.seal(lease), GROUP), [(0, PROJECT_TAG, b"\x07\0")])
        local.invalidate(binding="K", held={"K"}, route=RALLY)
        local.report("K", True)
        self.assertIsNone(local.capture())
        local.report("K", False)
        local.report("K", True)
        self.assertEqual(local.seal(local.capture()), group(mask=4))

    def test_rearm_across_churn_restore_and_focus_return(self):
        for field, other in (("owner", None), ("owner", 0), ("device", 2), ("mask", 0x220),
                             ("focus", "menu"), ("occurrence", 2), ("epoch", EPOCH + 1)):
            for before_cutoff in (False, True):
                local = Local()
                initial = getattr(local, field)
                local.report("X", True)
                reservation = None if before_cutoff else local.capture()
                local.invalidate(**{field: other})
                local.invalidate(**{field: initial})
                self.assertIsNone(local.seal(reservation))
                local.report("X", True)
                self.assertIsNone(local.capture())
                local.invalidate(held={"X"})  # reattach, device baseline still held
                local.report("X", True)
                self.assertIsNone(local.capture())
                local.report("X", False)
                local.report("X", True, fresh=False)  # synthetic toggle
                self.assertIsNone(local.capture())
                local.report("X", False)
                local.report("X", True)
                expected = group(mask=8) if before_cutoff else group(number=GROUP + 1)
                self.assertEqual(local.seal(local.capture()), expected)

    def test_semantic_ui_is_single_use_and_never_backdated(self):
        for redraw, expected in ((8 * 3, [group(), None]), (33 * 3, [None, group(mask=2)])):
            local = Local()
            local.invalidate(focus="panel")
            self.assertIsNone(local.activate_ui(4 * 3))
            self.assertEqual(local.activate_ui(5 * 3), "cmd_ring_full")
            rows = []
            for cutoff in (PERIOD, 2 * PERIOD):
                if cutoff - PERIOD <= redraw < cutoff:
                    self.assertEqual(local.frame(redraw, RALLY, RALLY),
                                     ("rally_button", [None, "stale_handle"]))
                rows.append(local.seal(local.capture(cutoff)))
            self.assertEqual(rows, expected)
            wire, = (row for row in rows if row)
            entry = receive(wire, {})
            control = CONTROL if redraw < PERIOD else CONTROL + 1
            self.assertEqual(State(control=control).step(entry).calls, ((2, "rally", "here"),))
            self.assertEqual(local.frame(120, RALLY), (None, ["stale_handle"]))

        local = Local()
        self.assertEqual(local.activate_ui(0), "so6_denied")
        local.invalidate(focus="panel")
        local.activate_ui(0)
        self.assertEqual(local.frame(1, (*RALLY[:2], "wait"), RALLY),
                         ("rally_button", ["stale_handle"] * 2))
        self.assertIsNone(local.capture())
        for kwargs in ({"finished": PERIOD}, {"fault": True}, {}):
            local.activate_ui(0)
            local.frame(1, RALLY, **kwargs)
            if not kwargs:
                local.invalidate(occurrence=2)
            self.assertIsNone(local.capture())
        local.activate_ui(0)
        self.assertEqual(local.frame(4 * PERIOD, RALLY), (None, ["stale_handle"]))
        local.activate_ui(4 * PERIOD + 1)
        local.frame(8 * PERIOD, RALLY, finished=8 * PERIOD + 2)
        self.assertIsNone(local.capture(9 * PERIOD))
        local.activate_ui(10 * PERIOD)
        local.frame(10 * PERIOD + 1)  # no submission by designated handler
        self.assertEqual(local.frame(10 * PERIOD + 2, RALLY), (None, ["stale_handle"]))

    def test_late_redraw_cannot_consume_a_future_gesture(self):
        local = Local()
        local.invalidate(focus="panel")
        local.activate_ui(PERIOD)
        self.assertEqual(local.frame(PERIOD - 1, RALLY), (None, ["stale_handle"]))
        self.assertIsNone(local.capture(PERIOD))
        self.assertEqual(local.frame(PERIOD, RALLY), ("rally_button", [None]))
        self.assertEqual(local.seal(local.capture(2 * PERIOD)), group(mask=2))
        local.activate_ui(3 * PERIOD)
        local.frame(3 * PERIOD, RALLY, finished=3 * PERIOD - 1)
        self.assertIsNone(local.capture(4 * PERIOD))

    def test_lead_reduction_does_not_backfill_a_skipped_press(self):
        local = Local(sample=21)
        for period in range(1, 17):
            local.report("X", True)
            self.assertIsNone(local.capture(period * PERIOD, issued=False))
            local.report("X", False)
        self.assertEqual(local.refusals, ["cmd_ring_full"] * 16)
        self.assertEqual(divmod(local.next_sample, 4), (5, 1))
        self.assertIsNone(local.capture(17 * PERIOD))
        local.report("X", True)
        fresh = local.capture(18 * PERIOD)
        self.assertEqual(local.seal(fresh), group(mask=4, number=5))
        with self.assertRaisesRegex(ValueError, "live reservation"):
            local.seal(fresh)

    def test_frame_costs_and_weakest_link(self):
        self.assertEqual(ISOLATED_BYTES, len(group().reliable))
        self.assertEqual((len(group().reliable), len(group(mask=15).reliable)), (15, 36))
        for separate, count in ((False, 3), (True, 2)):
            self.assertTrue(fits(113, 15 * (count - 1), separate))
            self.assertFalse(fits(0, 15 * count, separate))
        self.assertFalse(fits(114, 0, False))
        self.assertFalse(fits(114, -20, False))
        self.assertFalse(fits(-1, 0, False))
        for invalid in (-1, 0, 1, "false"):
            self.assertFalse(fits(0, 0, invalid))
        self.assertFalse(fits(0, 36, -1))
        for change in (dict(owner=None), dict(owner=0), dict(mask=0x220)):
            local = Local()
            local.invalidate(**change)
            local.report("X", True)
            self.assertIsNone(local.capture())
        for links in ((), iter(()), iter(((0, 0, False), (128, 0, False))), ((0, 0, False),)*4):
            local = Local()
            local.report("X", True)
            self.assertIsNone(local.capture(links=links))
            self.assertEqual(local.refusals, ["cmd_ring_full"])
            self.assertIsNone(local.capture())
        local = Local()
        local.report("X", True)
        self.assertEqual(local.seal(local.capture(links=iter(((0, 0, False),)))), group())

    def test_cut_before_partial_group_and_immutable_ingress(self):
        first_invalid = (2**32 - BASE - LEAD) & ~3
        local = Local(sample=first_invalid-1)
        local.report("X", True)
        self.assertEqual(local.seal(local.capture()), group(mask=8, number=first_invalid//4-1))
        local.report("X", False)
        local.report("X", True)
        for issued in (True, 1):
            self.assertRaises(ValueError, local.capture, issued=issued)
            self.assertEqual((local.next_sample, len(local.edges)), (first_invalid, 1))
        original = group()
        log = {}
        for field in ("source", "reliable"):
            changed = replace(original, **{field: bytearray(getattr(original, field))})
            self.assertRaises(ValueError, receive, changed, log)
        self.assertFalse(log)
        entry = receive(original, log)
        self.assertRaises(ValueError, State(control=CONTROL).step, entry, owner=(70.0, 81, 12))
        c = LEAD + first_invalid
        impossible = PENDING.pack(RUN, EPOCH, c, *OWNER, BASE+c, CANONICAL, 0, 0)
        self.assertRaises(ValueError, State(control=c).step, impossible)
        self.assertRaises(ValueError, State(control=c+1, pending=impossible).step)

    def test_ingress_denials(self):
        log = {}
        for sender, granted in ((0, True), (None, True), (float(SLOT), True),
                                (SLOT, False), (SLOT, "false")):
            with self.assertRaises(ValueError):
                receive(group(), log, sender=sender, granted=granted)
        for i in (0, 4, 8, 10, 11, 13, 14):
            data = bytearray(group().reliable)
            data[i] = 255
            self.assertRaises(ValueError, receive, replace(group(), reliable=bytes(data)), log)
        for i, value in ((0, 0), (1, GROUP+1), (6, 0), (6, 3), (6, 17), (12, 255)):
            data = bytearray(group().source)
            data[i] = value
            self.assertRaises(ValueError, receive, replace(group(), source=bytes(data)), log)
        self.assertFalse(log)

    def test_returning_channel_and_restored_retry_keys(self):
        wire, log = group(), {}
        entry = receive(wire, log)
        (key, row), = log.items()
        for channel in ((RUN, EPOCH-1), (RUN+1, EPOCH), (RUN, float(EPOCH)), [RUN, EPOCH]):
            self.assertRaises(ValueError, receive, wire, log, channel=channel)
        for index in (0, 1, 2, 5):
            alias = key[:index] + (float(key[index]),) + key[index+1:]
            self.assertRaises(ValueError, receive, wire, {alias: row})
        for bad in ((float(row[0]), row[1]), (row[0], bytearray(row[1])), list(row)):
            self.assertRaises(ValueError, receive, wire, {key: bad})
        self.assertIsNone(receive(wire, log.copy(), channel=(RUN, EPOCH)))
        self.assertEqual(log, {key: row})
        self.assertRaises(ValueError, State(control=CONTROL).step, entry, owner=(70, 0, 12))

    def test_retry_log_owns_checked_history_across_replacements(self):
        wire, raw = group(), {}
        expected = receive(wire, raw)
        (key, row), = raw.items()
        history = {key[:-1] + (i+1000,): row for i in range(4096)}
        log = RetryLog(history)
        history.clear()
        history[key] = (row[0], bytes(len(row[1])))
        self.assertEqual(receive(wire, log), expected)
        self.assertEqual(len(log._rows), 4097)
        for _ in range(96):
            self.assertIsNone(receive(wire, log))
            self.assertRaises(ValueError, receive, group(1), log)
        self.assertEqual(len(log._rows), 4097)
        self.assertRaises(ValueError, RetryLog, {key[:-1] + (0.0,): row})
        self.assertRaises(ValueError, RetryLog, {key: (row[0], bytearray(row[1]))})

    def test_invalid_control_or_variant_cannot_dispatch(self):
        for control, variant in ((CONTROL + 1, 0), (CONTROL, 2)):
            bad = PENDING.pack(RUN, EPOCH, control, *OWNER, BASE + control, CANONICAL, 0, variant)
            with self.assertRaisesRegex(ValueError, "invalid saved binding"):
                State(control=CONTROL).step(bad)
            with self.assertRaisesRegex(ValueError, "invalid saved binding"):
                State(control=CONTROL + 1, pending=bad).step()
        forged = PENDING.pack(RUN, EPOCH, CONTROL, 71, 81, 12, BASE + CONTROL, CANONICAL, 0, 0)
        for bad in (forged, EMPTY[:-1], None, bytearray(EMPTY)):
            with self.assertRaisesRegex(ValueError, "invalid saved binding"):
                State(control=CONTROL + 1, pending=bad).step(owner=(71, 81, 12))

    def test_clock_rejects_bad_restore_and_foreign_rate_domains(self):
        last = (1 << 64) - 1
        self.assertEqual(State(control=last - 1).step().control, last)
        for invalid in (-1, True, float(CONTROL), last, last + 1):
            self.assertRaises(ValueError, State(control=invalid).step)
        entry = receive(group(), {})
        for flag in ("agreed", "listener"):
            for invalid in (0, 1, None, "false"):
                with self.assertRaisesRegex(ValueError, "delivery flags"):
                    State(control=CONTROL).step(entry, **{flag: invalid})
        for invalid in (-1, 2, 6, 21, 30, True, 1.0):
            self.assertRaises(ValueError, State(rate=invalid).step)
            self.assertRaises(ValueError, State().step, new_rate=invalid)
        for invalid in (-1, 20, True, 0.0):
            self.assertRaises(ValueError, State(remainder=invalid).step)

    def test_correction_pause_restore_and_rebind(self):
        local, log = Local(), {}
        local.report("X", True)
        wire = local.seal(local.capture())
        local.invalidate(binding="Y")
        opening = State()
        predicted = opening.step(agreed=False).step(agreed=False)
        for _ in range(120):
            local.prompt()
            self.assertEqual(local.frame(0, RALLY), (None, ["stale_handle"]))
        self.assertEqual(opening, State())
        entry = receive(wire, log)
        self.assertIsNone(receive(wire, log))
        with self.assertRaisesRegex(ValueError, "conflict"):
            receive(group(1), log)
        self.assertEqual(next(iter(log.values())), (41, bytes.fromhex("4201 02000000 0000")))
        self.assertEqual(len(entry), 48)
        self.assertEqual(PENDING.unpack(entry), (17, 6, 41, 70, 81, 12, 341, 322, 0, 0))
        with self.assertRaises(BlockingIOError):
            opening.step().step(entry, agreed=False)
        # Correct both rows. The vote at 40 applies to 41, whose pause
        # takes effect at 42. Resume at 44 first permits a carry at 45,
        # which is also a legal group boundary for a roster cut.
        corrected = opening.step(new_rate=1).step(entry, new_rate=0)
        self.assertNotEqual(corrected, predicted)
        paused = corrected.step().step().step(new_rate=1)
        self.assertEqual(paused.control, 45)
        self.assertEqual((paused.remainder, paused.calls), (19, ()))
        restored = State(paused.control, paused.remainder, paused.rate, bytes(bytearray(paused.pending)))
        log.clear()
        with self.assertRaises(BlockingIOError):
            restored.step(agreed=False)
        delivered = restored.step(new_rate=20).step()
        self.assertEqual(delivered, paused.step(new_rate=20).step())
        self.assertEqual(delivered.calls, ((SLOT, "rally", "here"),))
        self.assertEqual(delivered.outcomes, ("delivered",))
        for change in (dict(owner=(71, 81, 12)), dict(owner=(70, 81, 13)), dict(listener=False)):
            cancelled = restored.step(**change).step()
            self.assertEqual(cancelled.calls, ())
            self.assertEqual(cancelled.outcomes, ("cancelled",))
        self.assertEqual(opening.step().step(entry).calls, delivered.calls)
        self.assertRaises(ValueError, replace(restored, pending=bytes([255]) * 48).step)


if __name__ == "__main__":
    unittest.main()
