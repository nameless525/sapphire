"""D19 UX4 / D35. One local crafting listener, mock endpoints, monotone milliseconds."""
from dataclasses import dataclass, replace
import unittest

if __package__:
    from . import m7_api
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_api


CALL = "Stage.input.play_haptic"
SIGNAL = "Stage.events.craft_station_beat"
PAD = (4, 1)  # open handle and connection generation
HD, TRIGGER, PULSE = "HapticEffect", "AdaptiveTriggerResistance", "AudioHapticPulse"


@dataclass(frozen=True)
class Effect:
    kind: str
    duration: int = 50
    strength: int = 180
    fallback: str = ""
    seal: int = 0  # asset_so6_class


BANK = {"forge_tap": Effect(HD, fallback="motors"), "resist": Effect(TRIGGER),
        "chime": Effect(PULSE), "sealed": Effect(HD, seal=2)}


@dataclass(frozen=True)
class Binding:
    owner: tuple = (2, 7)  # slot and birth
    device: tuple = PAD
    revision: int = 1
    grants: int = 0x202
    allowed: bool = True
    focused: bool = True
    rumble: bool = True
    scale: int = 50
    muted: bool = False
    audio_epoch: int = 3
    source_muted: bool = False
    routes: tuple = (HD, PULSE, TRIGGER)
    clamp: int = 0  # highest seal class that the observer-inclusive clamp lets pass


@dataclass(frozen=True)
class Request:
    receipt: tuple
    binding: Binding
    effect: Effect
    expires: int


class Output:
    """The producer supplies ordered releases. A copied request models a racing handoff."""
    def __init__(self):
        self.run_epoch = (11, 3)
        self.cursor = (40, 0)
        self.live = Binding()
        self.pending = set()
        self.active = None
        self.writes = []
        self.quarantined = set()

    def script_curve(self, cues=()):
        """A local curve or trigger effect. cues: the classes of the released cue, or of every cue in a receipt batch."""
        return "so6_denied" if max(cues, default=0) > self.live.clamp else None

    def release(self, receipt, key, now=0, *, credit=True, fault=False, cue=0):
        if receipt[:2] != self.run_epoch or receipt[2:] <= self.cursor:
            return "stale_handle"
        self.cursor = receipt[2:]
        b = self.live
        if (not b.allowed or not b.focused or b.grants & 0x202 != 0x202
                or max(cue, BANK[key].seal) > b.clamp):
            return "so6_denied"
        if not credit:
            return "cmd_ring_full"
        if (fault or not b.rumble or b.muted or not b.scale or not b.device
                or b.device[0] in self.quarantined):
            return None
        req = Request(receipt, b, BANK[key], now + 250)
        self.pending.add(req)
        return req

    def handoff(self, req, now, *, onset=None, reset_failed=False):
        # Transfer owns one pending credit. Consume it even on failed publication.
        if req not in self.pending:
            return
        self.pending.remove(req)
        b = self.live
        if b != req.binding or now >= req.expires or b.device[0] in self.quarantined:
            return
        e = req.effect
        if e.kind == PULSE and (b.source_muted or onset != (req.receipt, b.audio_epoch, now)):
            return
        route = next((r for r in (e.kind, e.fallback) if r and r in b.routes), None)
        if route:
            self.stop(failed=reset_failed)
            if b.device[0] in self.quarantined:
                return
            self.active = (b.device, req.receipt, now + e.duration)
            self.writes.append(("start", b.device, route, e.strength * b.scale // 100))

    def stop(self, *, failed=False):
        if self.active:
            device, _, _ = self.active
            self.writes.append(("neutral", device, 0, 0, 0, 0))  # motors and triggers
            if failed:
                self.quarantined.add(device[0])
                self.pending = {req for req in self.pending if req.binding.device[0] != device[0]}
            self.active = None

    def invalidate(self, *, failed=False, **changes):
        self.live = replace(self.live, revision=self.live.revision + 1, **changes)
        self.pending.clear()
        self.stop(failed=failed)

    def timer(self, token, now):
        if isinstance(token, Request):
            if now >= token.expires:
                self.pending.discard(token)
        elif token is not None and self.active == token and now >= token[2]:
            self.stop()


FIRST = (11, 3, 41, 1)
NEXT = (11, 3, 41, 2)


class HapticTests(unittest.TestCase):
    def test_public_grants_and_no_type_constructors(self):
        owner, = m7_api.search(CALL, "stage")
        self.assertIn("play_haptic(key: HapticKey) -> SapphireError?", owner["description"])
        self.assertFalse(list(m7_api.search(CALL, "sim")))
        for variant in (HD, TRIGGER, PULSE, "TriggerResistance"):
            self.assertFalse(list(m7_api.search("Stage.input." + variant, "stage")))
        alone = m7_api.estimate_grants([CALL], "stage")
        self.assertEqual((alone["namespace_mask"], alone["subscriptions"]), ("0x00000002", []))
        handler = m7_api.estimate_grants([CALL, SIGNAL], "stage")
        self.assertEqual((handler["namespace_mask"], int(handler["stage_event_mask"], 16)),
                         ("0x00000202", 1 << 5))

    def test_denied_spent_or_failed_callback(self):
        for changes in (dict(grants=2), dict(grants=512), dict(allowed=False), dict(focused=False)):
            out = Output()
            out.invalidate(**changes)
            self.assertEqual(out.release(FIRST, "forge_tap"), "so6_denied")
        out = Output()
        self.assertEqual(out.release(FIRST, "forge_tap", credit=False), "cmd_ring_full")
        self.assertEqual(out.release(FIRST, "forge_tap"), "stale_handle")
        self.assertIsNone(out.release(NEXT, "forge_tap", fault=True))
        self.assertEqual(out.writes, [])

    def test_seal_class_of_cue_batch_and_cooked_effect(self):
        for clamp in range(3):
            out = Output()
            out.invalidate(clamp=clamp)
            for cues, seal in (((), 0), ((0,), 0), ((2,), 2), ((0, 1, 0), 1), ((1, 2, 0), 2)):
                self.assertEqual(out.script_curve(cues), "so6_denied" if seal > clamp else None)
            for n, (key, cue, seal) in enumerate((("forge_tap", 0, 0), ("forge_tap", 1, 1), ("sealed", 0, 2),
                                                 ("sealed", 1, 2)), 1):
                got = out.release((11, 3, 41, n), key, cue=cue)
                self.assertEqual(got == "so6_denied", seal > clamp)
        self.assertEqual(out.writes, [])

    def test_neutralize_original_pad_even_if_active_pad_has_changed(self):
        for change in (dict(device=None), dict(device=(5, 1)), dict(owner=(2, 8)),
                       dict(focused=False), dict(allowed=False), dict(grants=0),
                       dict(rumble=False), dict(scale=0), dict(muted=True)):
            out = Output()
            out.handoff(out.release(FIRST, "resist"), 0)
            delayed = out.release(NEXT, "forge_tap")
            out.invalidate(**change)
            out.invalidate(device=PAD)
            out.handoff(delayed, 1)
            self.assertEqual(out.writes, [("start", PAD, TRIGGER, 90),
                                          ("neutral", PAD, 0, 0, 0, 0)])

    def test_redraw_rejoin_and_stale_expiry(self):
        out = Output()
        req = out.release(FIRST, "forge_tap")
        out.handoff(req, 0)
        first = out.active
        out.handoff(req, 5)
        self.assertEqual(out.release(FIRST, "forge_tap"), "stale_handle")
        out.handoff(out.release(NEXT, "forge_tap"), 10)
        out.timer(first, 50)
        self.assertEqual(out.active, (PAD, NEXT, 60))
        out.timer(out.active, 60)
        self.assertIsNone(out.active)
        out.invalidate()
        for old in (FIRST, NEXT, (11, 2, 99, 1)):
            self.assertEqual(out.release(old, "forge_tap"), "stale_handle")
        self.assertEqual([w[0] for w in out.writes], ["start", "neutral"] * 2)

    def test_failed_reset_and_reused_handle_require_neutral_baseline(self):
        out = Output()
        out.handoff(out.release(FIRST, "resist"), 0)
        old_timer = out.active
        out.invalidate(device=(4, 2), failed=True)
        out.handoff(out.release(NEXT, "resist"), 1)
        self.assertIsNone(out.active)
        out.quarantined.remove(4)  # native neutral baseline verified on reopen
        out.handoff(out.release((11, 3, 42, 1), "resist", 2), 2)
        out.timer(old_timer, 50)
        self.assertEqual(out.writes[-1], ("start", (4, 2), TRIGGER, 90))

    def test_suppression_consumes_credit_and_release_without_replay(self):
        for change in (dict(muted=True), dict(rumble=False), dict(scale=0), dict(device=None)):
            out = Output()
            out.invalidate(**change)
            self.assertEqual(out.release(FIRST, "resist", credit=False), "cmd_ring_full")
            self.assertIsNone(out.release(NEXT, "resist"))
            out.invalidate(muted=False, rumble=True, scale=100, device=PAD)
            self.assertEqual(out.release(NEXT, "resist"), "stale_handle")
            self.assertEqual(out.writes, [])

    def test_audio_needs_current_audible_matching_onset(self):
        for changes, onset in (({}, None), ({}, (NEXT, 3, 4)), ({}, (FIRST, 3, 3)),
                               ({}, (FIRST, 2, 4)), (dict(source_muted=True), (FIRST, 3, 4))):
            out = Output()
            out.invalidate(**changes)
            out.handoff(out.release(FIRST, "chime"), 4, onset=onset)
            self.assertEqual(out.writes, [])
        out = Output()
        out.handoff(out.release(FIRST, "chime"), 4, onset=(FIRST, 3, 4))
        self.assertEqual(out.writes, [("start", PAD, PULSE, 90)])

    def test_deadline_and_cooked_fallback(self):
        out = Output()
        out.invalidate(routes=("motors",))
        out.handoff(out.release(FIRST, "resist"), 0)
        out.handoff(out.release(NEXT, "forge_tap"), 250)
        self.assertEqual(out.writes, [])
        out.handoff(out.release((11, 3, 42, 1), "forge_tap", 250), 499)
        self.assertEqual(out.writes, [("start", PAD, "motors", 90)])

    def test_timer_reclaims_pending_without_handoff(self):
        out = Output()
        first = out.release(FIRST, "chime")
        second = out.release(NEXT, "resist", 1)
        out.timer(first, 249)
        self.assertEqual(out.pending, {first, second})
        out.timer(first, 250)
        self.assertEqual(out.pending, {second})
        out.handoff(second, 250)
        out.timer(first, 300)
        self.assertEqual(out.active, (PAD, NEXT, 300))

    def test_failed_replacement_cancels_other_delayed_requests(self):
        out = Output()
        out.handoff(out.release(FIRST, "resist"), 0)
        second = out.release(NEXT, "forge_tap", 1)
        third = out.release((11, 3, 42, 1), "chime", 2)
        out.handoff(second, 2, reset_failed=True)
        self.assertFalse(out.active or out.pending)
        self.assertIn(PAD[0], out.quarantined)
        out.quarantined.remove(PAD[0])  # native baseline verified
        out.handoff(third, 3, onset=(third.receipt, 3, 3))
        self.assertEqual([w[0] for w in out.writes], ["start", "neutral"])


if __name__ == "__main__":
    unittest.main()
