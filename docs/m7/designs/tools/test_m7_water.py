"""D39 water transitions and ML storage counterexamples, independent of hardware."""

from dataclasses import dataclass, replace
from itertools import permutations
from pathlib import Path
import re
import sys
import unittest

if __package__:
    from .test_m7_screen import hi0_inventory
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_screen import hi0_inventory


def design(number):
    path, = (Path(__file__).resolve().parents[1] / "subsystems").glob(f"*/m7-d{number}-*.md")
    return path.read_text(encoding="utf-8")


HI = design(39)
SWIM, DIVE = 3, 4
IDLE, DASH, LEDGE = 0, 1, 2


@dataclass(frozen=True)
class Actor:
    owner: tuple = (11, 7)  # actor, generation
    mode: int = SWIM
    phase: int = IDLE
    cursor: int = 0
    pending: tuple = ()


def resolve(actor, *, carry=True, grab=True, stamina=True, cancel=False):
    """One source control's simultaneous edges, with increasing per-owner ordinals."""
    if not carry:
        return actor
    keys = {}
    for owner, ordinal, button in actor.pending:
        if owner == actor.owner and ordinal > actor.cursor:
            if keys.setdefault(ordinal, button) != button:
                raise ValueError("conflicting press identity")
    row = replace(actor, cursor=max(keys, default=actor.cursor), pending=())
    buttons = set(keys.values())
    if cancel:
        return replace(row, phase=IDLE)
    if row.mode == SWIM:
        if "jump" in buttons and grab:
            return replace(row, phase=LEDGE)
        if "dodge" in buttons and stamina:
            return replace(row, mode=DIVE, phase=IDLE)
    elif row.mode == DIVE:
        if not stamina or {"jump", "dodge"} & buttons:
            return replace(row, mode=SWIM, phase=IDLE)
        if "dash" in buttons:
            return replace(row, phase=DASH)
    return row


class WaterActions(unittest.TestCase):
    def test_priority_and_pause(self):
        for doc in (design(8), HI):
            self.assertIn("jump to ledge first", doc)
            self.assertIn("distinct dodge", doc)
        self.assertNotIn("then dive, then ledge", HI)
        for order in permutations(("dodge", "jump", "dash")):
            queue = tuple(((11, 7), i, key) for i, key in enumerate(order, 1))
            for mode, grab, stamina, expected in [
                (SWIM, True, True, (SWIM, LEDGE)),
                (SWIM, False, True, (DIVE, IDLE)),
                (SWIM, False, False, (SWIM, IDLE)),
                (DIVE, True, True, (SWIM, IDLE)),
                (DIVE, True, False, (SWIM, IDLE)),
            ]:
                opening = Actor(mode=mode, pending=queue)
                paused = opening
                for _ in range(19):
                    paused = resolve(paused, carry=False)
                self.assertEqual(paused, opening)
                taken = resolve(replace(paused), grab=grab, stamina=stamina)
                self.assertEqual((taken.mode, taken.phase), expected)
                self.assertEqual((taken.cursor, taken.pending), (3, ()))
                # Revalidate after S1 invalidates the ledge. Never retry the dodge.
                after = resolve(taken, cancel=True)
                self.assertEqual(after.phase, IDLE)
                self.assertEqual(resolve(replace(after, pending=queue)), after)

    def test_miss_and_stale_generation(self):
        jump = ((11, 7), 1, "jump")
        for foreign in [(11, 6), (12, 7)]:
            row = Actor(pending=(jump, jump, (foreign, 95, "dodge")))
            self.assertEqual(resolve(row, grab=False), Actor(cursor=1))
        with self.assertRaises(ValueError):
            resolve(Actor(pending=(jump, ((11, 7), 1, "dodge"))), grab=False)
        dodge = ((11, 7), 2, "dodge")
        fresh = resolve(Actor(cursor=1, pending=(dodge,)))
        self.assertEqual(fresh.mode, DIVE)
        dash = replace(fresh, pending=(((11, 7), 3, "dash"),))
        self.assertEqual(resolve(dash).phase, DASH)
        self.assertEqual(resolve(dash, cancel=True), Actor(mode=DIVE, cursor=3))

    def test_release_before_sampling(self):
        self.assertIn("before S0 volume sampling, queued traversal presses", HI)
        self.assertIn("before queued presses, volume sampling or S1 motion", design(42))
        # A committed hole removes a saddle and forces a protected release.
        # A one-step freeze covers only the destination. A stale S0 sample
        # leaks the queued dodge through the freeze, even with correct depth.
        def opening(release_y, *, sample_before_release=False, carry=True):
            rider = Actor(mode=0, pending=(((11, 7), 1, "dodge"),))
            if not carry:
                return rider, 1, True
            sample_y = 200 if sample_before_release else release_y
            held = sample_y < 0
            # Clear liquid with a low 1 m capsule and a 0.75 swim line.
            if -release_y >= 750:
                rider = replace(rider, mode=SWIM)
            if not held:
                rider = resolve(rider)
            return rider, 0, False  # TTL spent, buffered ground jump cleared

        paused, ttl, buffered = opening(-800, carry=False)
        self.assertEqual((paused.cursor, ttl, buffered), (0, 1, True))
        released, ttl, buffered = opening(-800)
        self.assertEqual((released.mode, ttl, buffered), (SWIM, 0, False))
        self.assertEqual(opening(-800, sample_before_release=True)[0].mode, DIVE)
        self.assertEqual(opening(-750)[0].mode, SWIM)
        self.assertEqual(opening(-749)[0].mode, 0)


PAGE = 16 * 1024
CAP = int(re.search(r"separate `([\d,]+) B` reservation", HI)[1].replace(",", ""))


def round_up(n, alignment):
    return (n + alignment - 1) // alignment * alignment


def color_bytes(width, block, size, pitch=1):
    total = 0
    for side in (width, width // 2):
        blocks = round_up(side, block) // block
        total += 4 * blocks * round_up(blocks * size, pitch)
    return total


class CompactTextures(unittest.TestCase):
    def test_split_trim_filter(self):
        # A vertical bilinear footprint through the interior join of HI7's
        # logical trim. Use quarter-texel integer weights and a nonperiodic
        # pattern so layer bleed or per-layer clamping cannot pass by accident.
        for size in (256, 128, 64, 32):
            trim = list(range(2*size))
            layers = [[-2]*size, [-1]*size, trim[:size], trim[size:]]
            for first in range(2*size-1):
                for w in (1, 2, 3):
                    reference = (4-w)*trim[first] + w*trim[first+1]
                    layer, offset = divmod(first, size)
                    other, next_offset = divmod(first+1, size)
                    left = (4-w)*layers[2+layer][offset]
                    self.assertEqual(reference, left + w*layers[2+other][next_offset])
                    if first == size-1:
                        self.assertNotEqual(reference, left + w*layers[2+layer][-1])
                        self.assertNotEqual(reference, left + w*layers[other][next_offset])

    def test_layout_table(self):
        # Share the canonical HI0 resource inventory with test_m7_screen (RT-19),
        # excluding the color array and probe bank. Round every remaining texture
        # independently and share the two arenas within their classes.
        inv = hi0_inventory()
        resources = list(inv["non_color_probe_textures"]) + [inv["host_arena"], inv["device_arena"]]
        rest = sum(round_up(n, PAGE) for n in resources)
        self.assertEqual(rest, 30*PAGE)
        face = 4 * sum((32 >> level)**2 for level in range(6))
        self.assertEqual(8*PAGE - 24*face, 32)
        self.assertGreater(23*round_up(face, 256) + face, 8*PAGE)
        table = HI.split("| Color array, levels 0 and 1 |")[1].split("\n\n")[0]
        rows = [line.strip("|").split("|") for line in table.splitlines()[2:]]
        self.assertEqual([row[0].strip() for row in rows],
                         ["ASTC 8×8 `256²×4`", "RGBA8 `256²×4`", "RGBA8 `64²×4` trial",
                          "ASTC 8×8 `256²×4`, padded RF1"])
        for row in rows:
            name, *fields = row
            width = int(re.search(r"(\d+)²×4", name)[1])
            fmt = (8, 16) if "ASTC" in name else (1, 4)
            raw = color_bytes(width, *fmt)
            upload = color_bytes(width, *fmt, pitch=256)
            stride = round_up(face, 256) if "padded RF1" in name else face
            colors, probes = round_up(raw, PAGE), round_up(24*stride, PAGE)
            total = rest + colors + probes
            self.assertEqual([int(x.replace(",", "").replace("−", "-")) for x in fields],
                             [raw, upload, colors//PAGE, probes//PAGE, total//PAGE, total, total-CAP])

    def test_mip_padding_and_delayed_reader(self):
        tight = color_bytes(64, 1, 4)
        padded = color_bytes(64, 1, 4, 256)
        original = color_bytes(256, 8, 16)
        self.assertEqual(tight, original)
        other = 38 * PAGE
        self.assertLessEqual(other + tight, CAP)
        for storage in (tight + 1, padded, original + tight):
            self.assertGreater(other + round_up(storage, PAGE), CAP)


if __name__ == "__main__":
    unittest.main()
