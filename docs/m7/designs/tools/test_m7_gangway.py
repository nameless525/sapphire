"""D14. Portable critical cases. Full native checks live in gangway/verify.py."""
import json
from pathlib import Path
import sys
import unittest

if __package__:
    from .gangway import oracle as game, studio
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from gangway import oracle as game, studio


class Gangway(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.live = game.ticks(game.FOUR, 1, 528)

    def test_player_limit(self):
        self.assertTrue(self.live[1, 0, 0][0] & 1)
        self.assertFalse(game.ticks(game.FOUR, 1, 529)[1, 0, 0][0] & 1)
        self.assertTrue(game.ticks(game.FOUR, 1, 168, "BABA")[1, 0, 0][0] & 1)
        self.assertFalse(game.ticks(game.FOUR, 1, 169, "BABA")[1, 0, 0][0] & 1)

    def test_launch_preemption(self):
        def path(*requests):
            return game.policy(game.FOUR, 1, 528, self.live, requests)

        self.assertEqual(path(), ([(2, 180), (4, 264), (1, 768), (3, 852)], []))
        self.assertEqual(path(853), path())
        self.assertEqual(path(264), ([(2, 180), (1, 1212), (3, 1296), (4, 1800)],
                                     [(684, 1212)]))
        self.assertEqual(path(265), ([(2, 180), (4, 264), (1, 1296), (3, 1380)],
                                     [(768, 1296)]))
        self.assertEqual(path(852)[0][-1], (3, 1800))

    def test_wait_and_stacked_requests(self):
        queues = (((1, 0, 505, 10),), ((2, 1, 1, 11),))
        rows = game.ticks(queues, 0, 1)
        self.assertEqual(game.policy(queues, 0, 1, rows, ()), ([(2, 1), (1, 505)], []))
        queues = (((1, 0, 200, 8), (2, 0, 704, 8)), ())
        rows = game.ticks(queues, 2, 100)
        for second in (80, 81, 503, 504, 604):
            self.assertEqual(game.policy(queues, 2, 100, rows, (80, second)),
                             ([(1, 0), (2, 704)], [(504, 604), (604, 704)]))

    def test_interior_and_stopping_places(self):
        path = game.policy(game.FOUR, 1, 528, self.live, (264,))
        points = list(game.frame_rows(game.FOUR, path, [179, 180, 264, 684, 1211, 1212, 2304]))
        self.assertEqual(len(points), 56)
        q = game.SCALE
        self.assertEqual(points[-8:], [14*q, 3*q//4, 13*q, 3*q//4,
                                       -2*q, -3*q//4, -q, -3*q//4])
        # The first B clears at 684, 36 ticks before coming to rest.
        self.assertEqual(points[28], -3*q//2)

    def test_studio_runs(self):
        raw = studio.TARGET.read_bytes()
        body = raw.split(b"const sapphireGangwayData = ", 1)[1].removesuffix(b";\n")
        data = json.loads(body)
        self.assertEqual(raw, studio.render(data))
        self.assertEqual(data["queues"], json.loads(json.dumps(game.FOUR)))
        self.assertEqual(data["duration"], 528)
        self.assertEqual(data["travel"], {"1": 540, "2": 540, "3": 504, "4": 504})
        self.assertEqual([a["limit"] for a in data["attacks"]], [0, None, 48, 108, 168, 132])
        for attack in data["attacks"]:
            self.assertEqual(attack["earliest"], studio.continuation(attack["order"]))
        self.assertEqual([r["through"] for r in data["runs"]], [*range(181), 264, 768, 852])
        for block in data["runs"]:
            launches, holds = game.policy(game.FOUR, 1, 528, self.live, (block["through"],))
            self.assertEqual(block["launches"], [list(row) for row in launches])
            self.assertEqual(holds, [(block["begin"], block["begin"] + 528)])


if __name__ == "__main__":
    unittest.main()
