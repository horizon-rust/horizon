"""Dedicated server console barriers with a real pipe and no game data."""
from pathlib import Path
import sys
import tempfile
import unittest

from tools.test_dedicated_server_parity import Server, game_time


class Console(unittest.TestCase):
    def test_clock_queries_ignore_old_replies_and_fail_on_eof(self):
        with tempfile.TemporaryDirectory() as root:
            directory = Path(root) / 'server'
            directory.mkdir()
            # Emit both spellings and close stdout without answering a third query.
            script = """
for reply in ['The time is 41', 'The game time is 42']:
    input()
    print('unrelated output')
    print(reply, flush=True)
"""
            server = Server([sys.executable, '-c', script], directory, 'console')
            try:
                self.assertEqual(game_time(server, 5), 41)
                self.assertEqual(game_time(server, 5), 42)
                with self.assertRaisesRegex(AssertionError, 'server output ended'):
                    server.wait_for('never printed', timeout=5)
            finally:
                server.stop()
                server.process.stdin.close()
                server.process.stdout.close()
