"""The traversal clips (M6 A16b): what's committed is what `traversal.py` writes, a climb's held hands stay on the
face while the body climbs past them, and a move's clip lasts as long as its move."""
import math
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import traversal
from pose import add, length, qrot, sub
from rig import REPO

MOVES = Path(REPO, 'content/combat/player/player.moves.ron')


def move_ticks(name):
    """A move's startup, active and recovery, from the player's moves document."""
    text = MOVES.read_text()
    at = text.index(f'name: "{name}"')
    numbers = [int(re.search(rf'{field}: (\d+)', text[at:]).group(1)) for field in ('startup', 'active', 'recovery')]
    return sum(numbers)


class TraversalClips(unittest.TestCase):
    def test_reordered_document_reads_only_the_fighters_movement_and_named_moves_root(self):
        with tempfile.TemporaryDirectory() as folder:
            self.addCleanup(setattr, traversal, 'MOVES', traversal.MOVES)
            traversal.MOVES = Path(folder) / "player.moves.ron"
            traversal.MOVES.write_text("""(data: (
                moves: [
                    (name: "wrong", motion: (root: []), hitboxes: [(shape: Capsule(
                        radius: 0.22,
                    ))]),
                    (name:"vault",motion:(root:[(offset:(0,1,2), /* at: 1, */ at:15)])),
                ],
                fighter:(movement:(radius:0.3)),
            ))""", encoding='utf-8')
            self.assertEqual(traversal.profile_number("radius"), 0.3)
            self.assertEqual(traversal.move_root("vault"), [(15, (0, 1, 2))])
            with self.assertRaisesRegex(ValueError, "missing root for jump"):
                traversal.move_root("jump")

    def test_the_profile_and_the_root_tables_are_the_moves_documents(self):
        self.assertEqual((traversal.RADIUS, traversal.SKIN, traversal.CLIMB_SPEED), (0.3, 0.01, 1.5))
        self.assertEqual(traversal.move_root('mantle_high')[0], (10, (0.0, 1.0, 0.0)))
        for name in ('mantle_low', 'mantle_high', 'vault'):
            self.assertEqual(len(traversal.move_root(name)), 4, name)

    def test_the_sets_grapple_hang_is_the_one_the_grapple_clip_is_keyed_for(self):
        # The set's `grapple_hang` (`frames.py`'s TRAVERSAL, in the moves document) pulls her feet as far under the
        # anchor as the clip keys her hands on it.
        hang = float(re.search(r'grapple_hang: ([\d.]+),', MOVES.read_text()).group(1))
        self.assertAlmostEqual(hang, traversal.GRAPPLE_HANG, places=6)

    def test_the_face_ik_knows_the_face_the_clips_are_keyed_against(self):
        # `ik/face.rs` pulls each limb by the face's depth against `WALL`.
        face = Path(REPO, 'crates/sapphire_body_pose/src/ik/face.rs').read_text()
        wall = float(re.search(r'const AUTHORED_WALL: f32 = ([\d.]+);', face).group(1))
        self.assertAlmostEqual(wall, traversal.WALL, places=6)

    def test_the_committed_clips_are_what_the_module_writes(self):
        for build in traversal.BUILDERS:
            move = build()
            path = traversal.OUT / f'{move.name}.keypose.ron'
            self.assertEqual(path.read_text(), move.ron(), f'run tools/motion/traversal.py --write ({move.name})')
            meta = Path(str(path) + '.meta').read_text()
            self.assertEqual(meta, traversal.sidecar(move.name))

    def test_a_cycle_ends_where_it_starts(self):
        for build in (traversal.climb_hang, traversal.climb_up, traversal.climb_down, traversal.climb_left,
                      traversal.climb_right, traversal.glide, traversal.swim_tread, traversal.swim_surface,
                      traversal.swim_drift, traversal.swim_under):
            move = build()
            first, last = move.keys[0], move.keys[-1]
            self.assertEqual(last['tick'], move.ticks, move.name)
            self.assertEqual(first['rounded'], last['rounded'], move.name)

    def test_a_held_hand_stays_on_the_face_while_the_body_climbs_past(self):
        # Over the half of a cycle a hand holds, its wrist in the world (the model's place plus the body's
        # travel at the controller's speed) moves under a millimetre, and stays a wrist's offset off the face.
        for build, travel in ((traversal.climb_up, (0.0, 1.0, 0.0)), (traversal.climb_down, (0.0, -1.0, 0.0)),
                              (traversal.climb_left, (1.0, 0.0, 0.0)), (traversal.climb_right, (-1.0, 0.0, 0.0))):
            move = build()
            for hand, phase in (('LeftHand', traversal.CLIMB_PHASE['lh']), ('RightHand', traversal.CLIMB_PHASE['rh'])):
                start = round(((1.0 - phase) % 1.0) * move.ticks)
                held = []
                for tick in range(start, start + move.ticks // 2 + 1, 2):
                    key = next(k for k in move.keys if k['tick'] == tick % move.ticks)
                    body = tuple(v * traversal.CLIMB_SPEED * (tick - start) / 60.0 for v in travel)
                    held.append(add(key['pose'].pos[hand], body))
                for at in held:
                    self.assertLess(length(sub(at, held[0])), 1e-3, f'{move.name} {hand}')
                    self.assertAlmostEqual(at[2], traversal.WALL - traversal.WRIST_OFF, places=3)

    def test_a_reach_lifts_off_and_lands_at_rest_along_the_face(self):
        # A reach is eased in the world: over its first and last ticks the wrist moves under 1.2 cm along the
        # face in the world (1.0 cm as keyed; easing in the model, as first built, moved it 3 cm), and over the
        # whole reach it goes the cycle's stride.
        for build, travel in ((traversal.climb_up, (0.0, 1.0, 0.0)), (traversal.climb_down, (0.0, -1.0, 0.0)),
                              (traversal.climb_left, (1.0, 0.0, 0.0)), (traversal.climb_right, (-1.0, 0.0, 0.0))):
            move = build()
            stride = traversal.CLIMB_SPEED * move.ticks / 60.0
            for hand, phase in (('LeftHand', traversal.CLIMB_PHASE['lh']), ('RightHand', traversal.CLIMB_PHASE['rh'])):
                lift = round(((0.5 - phase) % 1.0) * move.ticks)

                def along(tick):
                    key = next(k for k in move.keys if k['tick'] == tick % move.ticks)
                    body = tuple(v * traversal.CLIMB_SPEED * tick / 60.0 for v in travel)
                    at = add(key['pose'].pos[hand], body)
                    return (at[0], at[1])

                half = move.ticks // 2
                for first, second in ((lift, lift + 1), (lift + half - 1, lift + half)):
                    moved = math.dist(along(first), along(second))
                    self.assertLess(moved, 0.012, f'{move.name} {hand} ticks {first} to {second}')
                self.assertAlmostEqual(math.dist(along(lift), along(lift + half)), stride, delta=1e-3,
                                       msg=f'{move.name} {hand}')

    def test_a_held_hand_is_flat_on_the_face_from_its_holds_first_tick_to_its_last(self):
        # Every key of every climbing clip where a wrist is within the peel of its hold: the palm (halfway to the
        # middle finger's root) at the held palm's depth, and while the wrist is on the hold the palm toward the
        # face, the fingers tipped `HOLD_TILT` onto it.
        palm = traversal.PALM
        held = traversal.WALL - traversal.WRIST_OFF
        depth = palm[0] * math.sin(math.radians(traversal.HOLD_TILT)) - palm[1] * math.cos(
            math.radians(traversal.HOLD_TILT))
        for build in (traversal.climb_hang, traversal.climb_up, traversal.climb_down, traversal.climb_left,
                      traversal.climb_right):
            move = build()
            on = 0
            for key in move.keys:
                pose = key['pose']
                for side, mirror in (('Left', 1.0), ('Right', -1.0)):
                    out = held - pose.pos[side + 'Hand'][2]
                    if out > traversal.PEEL + 1e-4:
                        continue
                    rotation = pose.rot[side + 'Hand']
                    at = add(pose.pos[side + 'Hand'], qrot(rotation, (mirror * palm[0], palm[1], palm[2])))
                    where = f'{move.name} tick {key["tick"]} {side}'
                    self.assertAlmostEqual(at[2], held + depth, delta=1.5e-3, msg=where)
                    if out < 1e-4:
                        on += 1
                        normal = qrot(rotation, (0.0, -1.0, 0.0))
                        tilt = math.degrees(math.acos(max(-1.0, min(1.0, normal[2]))))
                        self.assertAlmostEqual(tilt, traversal.HOLD_TILT, delta=1.0, msg=where)
            self.assertGreater(on, len(move.keys), move.name)

    def test_a_strokes_cycle_places_its_stroke_where_the_arms_reach_ahead(self):
        # Each stroke's cycle sends `stroke` at its first tick, where the wrists are furthest ahead along the trunk,
        # and plays in place; the clips without strokes place no event.
        for build in (traversal.swim_surface, traversal.swim_under):
            move = build()
            self.assertEqual(traversal.EVENTS[move.name], [(0, 'stroke')])
            self.assertEqual(move.ticks, traversal.STROKE)
            self.assertIn('(tick: 0, name: "stroke")', traversal.sidecar(move.name))
            self.assertTrue(all(key['root'] == (0.0, 0.0, 0.0) for key in move.keys), move.name)
        for name in ('swim_tread', 'swim_drift', 'swim_dive', 'glide'):
            self.assertNotIn('events', traversal.sidecar(name), name)

    def test_the_low_mantles_hands_plant_on_the_ledge_through_the_push(self):
        move = traversal.mantle_low()
        roots = traversal.move_root(move.name)
        for tick in (4, 9, 14):
            key = next(k for k in move.keys if k['tick'] == tick)
            pose, _, _ = move.sample(tick)  # rounds turns to tenths of a degree
            pose.hips = tuple(round(v, 3) for v in pose.hips)  # as Move.ron writes them
            pose.fk()
            root = traversal.table_root(roots, tick)
            for side, x in (('Left', 0.22), ('Right', -0.22)):
                with self.subTest(tick=tick, side=side):
                    self.assertLess(key['reach_errors'][side + ' arm'], 0.001)
                    self.assertLess(key['reach_errors'][side + ' leg'], 0.001)
                    wrist = add(root, pose.pos[side + 'Hand'])
                    self.assertLess(length(sub(wrist, (x, 1.03, 0.46))), 0.001)

    def test_a_moves_clip_lasts_as_long_as_its_move(self):
        for build in (traversal.mantle_low, traversal.mantle_high, traversal.vault, traversal.grapple):
            move = build()
            self.assertEqual(move.ticks, move_ticks(move.name), move.name)
            self.assertEqual(move.keys[-1]['tick'], move.ticks, move.name)
            # In place: the move's table drives the root.
            self.assertTrue(all(key['root'] == (0.0, 0.0, 0.0) for key in move.keys), move.name)


if __name__ == '__main__':
    unittest.main()
