import json
import unittest

from tools.server_restart_bench import Bots, spot


class ServerRestartBenchTests(unittest.TestCase):
    def test_spots_are_distinct_and_leave_the_world_spawn_free(self):
        for bots in (1, 8, 9, 80):
            spots = {spot(i, bots) for i in range(bots)}
            self.assertEqual(len(spots), bots)
            self.assertNotIn((0, 0), spots)

    def test_only_bots_that_came_back_count_as_returned(self):
        bots = Bots.__new__(Bots)
        bots.n = 3
        # Bot 0 comes back, bot 1 is lost again after coming back, bot 2 never leaves.
        events = [("ready", 0, 1), ("ready", 1, 1), ("ready", 2, 1), ("lost", 0, 11), ("lost", 1, 11),
                  ("ready", 0, 14), ("ready", 1, 15), ("lost", 1, 16)]
        lines = [json.dumps({"event": e, "bot": b, "unix_ms": s * 1000}) for e, b, s in events]
        bots.output = type("Output", (), {"lines": [(0.0, line) for line in lines]})()
        self.assertEqual(bots.returned(10), {0: 14})
        self.assertEqual(bots.in_play(), {0, 2})


if __name__ == "__main__":
    unittest.main()
