"""One failed capture must interrupt the other side and keep the original failure."""
import os
import subprocess
import sys
import threading
import unittest

from tools.test_secure_chat_parity import play_pair


class SecureChatPair(unittest.TestCase):
    @unittest.skipIf(os.name == 'nt', 'the Windows runner starts one side at a time')
    def test_second_side_failure_stops_the_first_client(self):
        started = threading.Event()
        stopped = []

        def play(label, scenario, track):
            if label == 'horizon':
                self.assertTrue(started.wait(10))
                raise RuntimeError('failed online')
            with subprocess.Popen([sys.executable, '-c', 'input()'], stdin=subprocess.PIPE) as client:
                try:
                    track(client)
                    started.set()
                    stopped.append(client.wait(timeout=10))
                finally:
                    if client.poll() is None:
                        client.kill()

        with self.assertRaisesRegex(RuntimeError, 'failed online'):
            play_pair(play, [('vanilla', 'offline'), ('horizon', 'online')])
        self.assertEqual(len(stopped), 1)
        self.assertLess(stopped[0], 0)
