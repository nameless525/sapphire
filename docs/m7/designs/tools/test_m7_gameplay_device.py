"""D11/D36/D40/D41/D43. Synthetic native input vectors, decoded through the replay reader."""
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_handoff import ACTOR, read_actions
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_handoff import ACTOR, read_actions


TOUCH = 1 << 8
LIGHT = 1
PERIOD = 50  # thirds of a millisecond
OWNERS = {81: (12, 2)}


class Device:
    """One actor. Reports are in native sequence order after routing and deadzones."""
    def __init__(self):
        self.calls = 0
        self.glyph = None
        self.generation = 0
        self.disarm()

    def disarm(self):
        self.generation += 1
        self.await_neutral = self.generation > 1
        self.gameplay = None
        self.waiting = self.shown = self.stick_tap = 0

    def report(self, device, event, slot=2, generation=None):
        if generation is not None and generation != self.generation:
            return
        self.glyph = device
        if slot != 2:
            return
        if self.await_neutral:
            # The native mapper reports a complete baseline for this route.
            if event == "route_neutral":
                self.await_neutral = False
            return
        if event not in ("move_zone_down", "light_tap", "forward_tap"):
            return
        self.gameplay = device
        if event == "light_tap":
            self.waiting += 1
        elif event == "forward_tap":
            self.stick_tap = 127

    def next_actions(self):
        # M6 tap subset. Successive presses of the same verb need a release row.
        self.calls += 1
        self.shown = LIGHT if self.waiting and not self.shown else 0
        if self.shown:
            self.waiting -= 1
        z, self.stick_tap = self.stick_tap, 0
        return self.shown, z

    def issue(self):
        buttons, z = self.next_actions()
        if self.gameplay == "touch":
            buttons |= TOUCH
        if not buttons and not z:
            return b"\x00"
        return b"\x01" + ACTOR.pack(81, 12, 2, 0, buttons, 0, z, 0)


def replay(rows):
    """Carry-row targeting follows sealed metadata. Only low bits produce edges."""
    previous = 0
    trace = []
    for data in rows:
        actors = read_actions(data, OWNERS)
        buttons = actors[0][4] if actors else 0
        held = buttons & 255
        trace.append(("touch" if buttons & TOUCH else "soft", held & ~previous, previous & ~held))
        previous = held
    return trace


class GameplayDevice(unittest.TestCase):
    def test_resume_requires_current_route_baseline_and_fresh_edge(self):
        device = Device()
        old = device.generation
        device.report("touch", "light_tap", generation=old)
        device.report("touch", "light_tap", generation=old)
        sealed = device.issue()
        device.disarm()
        current = device.generation
        device.report("touch", "route_neutral", generation=old)
        device.report("pad", "route_neutral", slot=1, generation=current)
        device.report("touch", "light_tap", generation=current)
        release = device.issue()
        device.report("pad", "route_neutral", generation=current)
        device.report("touch", "light_tap", generation=old)
        neutral = device.issue()
        device.report("pad", "light_tap", generation=current)
        self.assertEqual((release, neutral), (b"\0", b"\0"))
        self.assertEqual(replay([sealed, release, neutral, device.issue()]),
                         [("touch", 1, 0), ("soft", 0, 1),
                          ("soft", 0, 0), ("soft", 1, 0)])

    def test_sealed_touch_rows_ignore_prompt_activity(self):
        reports = [
            (4 * 3, "touch", "move_zone_down"),  # centered gameplay thumb
            (6 * 3, "keyboard", "unbound"),
            (PERIOD, "touch", "light_tap"),  # exactly at deadline
            (PERIOD + 1, "keyboard", "ime"),
            (PERIOD + 2, "pad", "light_tap", 0),  # someone else's controller
            (2 * PERIOD + 1, "touch", "move_zone_down"),
            (2 * PERIOD + 2, "pad", "light_tap"),  # last eligible source wins
            (2 * PERIOD + 3, "touch", "repeat_virtual"),
            (3 * PERIOD + 1, "touch", "ui_tap"),
        ]
        for redraws in ([], [8 * 3], [33 * 3], range(120)):
            device, rows = Device(), []
            timeline = [(i * PERIOD, 0, ()) for i in range(1, 6)]
            timeline += [(t, 1, args) for t, *args in reports]
            timeline += [(t, 2, ()) for t in redraws]
            for _, event, args in sorted(timeline, key=lambda item: item[:2]):
                if event == 0:
                    rows.append(device.issue())
                elif event == 1:
                    device.report(*args)
                else:
                    device.glyph = "keyboard"

            touch_only = bytes.fromhex("01 51000000 0c000000 02 00 0001 00 00 00")
            touch_light = bytes.fromhex("01 51000000 0c000000 02 00 0101 00 00 00")
            pad_light = bytes.fromhex("01 51000000 0c000000 02 00 0100 00 00 00")
            # The pad wins on row 3 while the latch emits a release. The new
            # light tap follows on row 4. The UI tap cannot turn it into touch.
            self.assertEqual(rows, [touch_only, touch_light, b"\x00", pad_light, b"\x00"])
            expected = [("touch", 0, 0), ("touch", 1, 0), ("soft", 0, 1),
                        ("soft", 1, 0), ("soft", 0, 1)]
            self.assertEqual(replay(rows), expected)
            predicted = [rows[0], b"\x00", *rows[2:]]
            self.assertNotEqual(replay(predicted), expected)
            device.report("touch", "move_zone_down")
            predicted[1] = bytes(bytearray(rows[1]))  # late correction
            self.assertEqual(replay(predicted), expected)
            self.assertEqual(device.calls, len(rows))

    def test_clear_private_taps_preserve_sealed_release(self):
        for disarm in (False, True):
            device = Device()
            device.report("keyboard", "light_tap")
            device.report("keyboard", "light_tap")
            opening = device.issue()
            device.report("keyboard", "forward_tap")
            if disarm:
                device.disarm()
            rows = [opening, device.issue(), device.issue(), device.issue()]
            if disarm:
                self.assertEqual(rows[1:], [b"\0"] * 3)
                self.assertEqual(replay(rows), [("soft", 1, 0), ("soft", 0, 1),
                                                ("soft", 0, 0), ("soft", 0, 0)])
            else:
                self.assertEqual(read_actions(rows[1], OWNERS)[0][6], 127)
                self.assertEqual(replay(rows)[2], ("soft", 1, 0))

    def test_device_mode_survives_idle_but_not_reassignment(self):
        device = Device()
        device.report("touch", "move_zone_down")
        row = device.issue()
        device.report("keyboard", "release")
        self.assertEqual(device.issue(), row)
        device.disarm()
        device.report("touch", "repeat_virtual")
        self.assertEqual(device.issue(), b"\x00")


if __name__ == "__main__":
    unittest.main()
