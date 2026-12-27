"""Cancellation of concurrent NoAI captures, using two real console processes without game data."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from tools.test_dragon_no_ai_parity import Captures


# The first server waits forever for more input. Only once it is running does
# the second server exit or interrupt the harness alone, leaving both children alive.
DRIVER = """
import os, sys
from pathlib import Path
from tools.test_dragon_no_ai_parity import run_pair

out = Path(sys.argv[1])
os.mkfifo(out / 'ready')
first = "open('../ready', 'w').close(); import sys; sys.stdin.read()"
second = "open('../ready').close(); " + sys.argv[2]
commands = {key: [sys.executable, '-c', cmd] for key, cmd in [('vanilla', first), ('horizon', second)]}
run_pair(commands, [], out)
"""


class DragonCapturesTest(unittest.TestCase):
    @unittest.skipUnless(os.name == 'posix', 'parallel captures and POSIX signals')
    def test_blocked_first_server_does_not_delay_cancellation(self):
        for action, error in [('raise SystemExit(23)', 'horizon.log'),
                              ('import os, signal, sys; os.kill(os.getppid(), signal.SIGINT); sys.stdin.read()',
                               'KeyboardInterrupt')]:
            with self.subTest(action=action), tempfile.TemporaryDirectory() as folder:
                result = subprocess.run([sys.executable, '-c', DRIVER, folder, action], timeout=15,
                                        cwd=Path(__file__).resolve().parents[1], capture_output=True, text=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(error, result.stderr)

    def test_process_registered_after_cancel_is_stopped(self):
        captures = Captures()
        with subprocess.Popen([sys.executable, '-c', 'import sys; sys.stdin.read()'], stdin=subprocess.PIPE) as child:
            captures.cancel()
            captures.track(child)
            self.assertNotEqual(child.wait(timeout=5), 0)
