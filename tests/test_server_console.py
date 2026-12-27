"""Dedicated server console barriers with a real pipe and no game data."""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

from tools import test_locator_bar_parity as locator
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


class FlatWorld(unittest.TestCase):
    def test_only_the_pristine_world_is_shared_and_only_within_one_run(self):
        with tempfile.TemporaryDirectory() as root, patch.object(locator.lab, 'LOCAL', Path(root)), \
                patch.dict(os.environ, PARITY_SHIM_RUN='first', PARITY_SHIM_REAL_PATH='java', PARITY_SHIM_HARNESS=''):
            def generate(command, build):
                # The input changes as the test moves between batches.
                world = build / 'generate/world'
                world.mkdir(parents=True, exist_ok=True)
                (world / 'level.dat').write_text(source)
                (build / 'generate.log').write_text(source)
                return world

            def copy(name):
                return locator.generate_world(['java'], Path(root) / name, share=True) / 'level.dat'

            with patch.object(locator, '_generate_world', generate):
                source = 'initial'
                copy('a').write_text('mutated')
                source = 'next'
                self.assertEqual(copy('b').read_text(), 'initial')
                os.environ['PARITY_SHIM_RUN'] = 'second'
                self.assertEqual(copy('c').read_text(), 'next')
                del os.environ['PARITY_SHIM_REAL_PATH']
                source = 'fresh'
                self.assertEqual(copy('d').read_text(), 'fresh')
