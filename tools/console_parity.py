"""Runs one list of console commands on a vanilla dedicated server and on Horizon's, and compares the answers.

A harness gives `main` a script, a function from a `Console` to a dict of answers. Both servers serve a copy of one flat
world with one player on it, who stands still unless the script moves them.
"""
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import time

try:
    from . import fast_bins, lab, test_rust_parity as base, test_server_knockback_parity as players
    from .paired_captures import Captures, stop_server
    from .test_dedicated_server_parity import Server, wait_ticks
    from .test_locator_bar_parity import generate_world
except ImportError:
    import fast_bins
    import lab
    import test_rust_parity as base
    import test_server_knockback_parity as players
    from paired_captures import Captures, stop_server
    from test_dedicated_server_parity import Server, wait_ticks
    from test_locator_bar_parity import generate_world

PLAYER = 'Alice'


class Console:
    """The console of one of the two servers."""

    def __init__(self, server):
        self.server = server

    def run(self, *commands):
        for command in commands:
            self.server.console(command)

    def ticks(self, count):
        wait_ticks(self.server, count)

    def data(self, selector, path):
        return players.server_data(self.server, selector, path)

    def passes(self, condition):
        """Whether `execute` finds `condition` true."""
        start = len(self.server.lines)
        self.run(f'execute {condition}')
        return self.reply(start, r'Test (passed|failed)', condition).group(1) == 'passed'

    def reply(self, start, pattern, what, timeout=60):
        """The first match of `pattern` in the log from line `start` on."""
        deadline = time.time() + timeout
        while time.time() < deadline:
            for line in self.server.lines[start:]:
                if match := re.search(pattern, line):
                    return match
            if self.server.eof:
                break
            time.sleep(0.02)
        raise AssertionError(f'{self.server.log_path.name}: no answer to {what!r}: {self.server.lines[start:][-5:]}')

    def until(self, what, done, ticks=600):
        for _ in range(ticks // 5):
            if done():
                return
            self.ticks(5)
        raise AssertionError(f'{self.server.log_path.name}: {what} did not happen in {ticks} ticks')


def run_side(script, label, server_command, client_command, build, world, captures=None):
    captures = captures or Captures()
    directory = build / label
    port = players.server_dir(directory, world)
    server = Server(server_command, directory, label)
    try:
        captures.track(server.process, f'{label} server', server.log_path)
        server.wait_for(r'Done \(')
        with players.script_client(label, client_command, port, build / f'{label}.txt', captures, 60) as (client, _):
            client.stdin.write(f'join {PLAYER}\n')
            client.stdin.flush()
            server.wait_for(rf'{PLAYER} joined the game', timeout=120)
            wait_ticks(server, 20)
            return script(Console(server))
    finally:
        stop_server(server, captures)


def run(name, script, setup, scope):
    """`setup` holds the answers that vanilla has to give for the script to have tested anything."""
    lock, jars, libraries = base.verify_artifacts()
    build = lab.LOCAL / name
    build.mkdir(parents=True, exist_ok=True)
    classes = build / 'classes'
    shutil.rmtree(classes, ignore_errors=True)
    classes.mkdir()
    dependencies = os.pathsep.join(map(str, [jars['server'], *libraries]))
    java = lab.ROOT / 'mods/horizon/src/test/java'
    subprocess.run(['javac', '--release', str(lock['minecraft']['java_major']), '-proc:none', '-nowarn', '-sourcepath',
                    java, '-cp', dependencies, '-d', classes, java / 'dev/horizonlab/parity/KnockbackClient.java'],
                   cwd=lab.ROOT, check=True, capture_output=True)
    subprocess.run(fast_bins.command('horizon-client'), cwd=lab.ROOT, check=True, capture_output=True)
    metadata = json.loads(subprocess.check_output(['cargo', 'metadata', '--no-deps', '--format-version', '1'],
                                                  cwd=lab.ROOT, text=True))
    binary = Path(metadata['target_directory']) / 'fast' / ('horizon-client.exe' if os.name == 'nt' else 'horizon-client')
    vanilla_server = ['java', '-Xmx2g', '-Duser.timezone=UTC', '-cp', dependencies, 'net.minecraft.server.Main', 'nogui']
    horizon_server = [binary, '--resources', lab.RESOURCES, '--dedicated', '--nogui']
    client = ['java', '-Xmx1g', '-cp', str(classes) + os.pathsep + dependencies, 'dev.horizonlab.parity.KnockbackClient']
    world = generate_world(vanilla_server, build, share=True)

    def side(*args):
        return run_side(script, *args)
    vanilla, horizon = players.run_pair(side, vanilla_server, horizon_server, client, build, world)
    for label, found in (('vanilla', vanilla), ('horizon', horizon)):
        (build / f'{label}.json').write_text(json.dumps(found, indent=1))
    wrong = {key: vanilla[key] for key, value in setup.items() if vanilla[key] != value}
    if wrong:
        raise AssertionError(f'the script does not do on vanilla what it is meant to: {wrong}')
    differ = [f'{key}: vanilla {vanilla[key]!r}, horizon {horizon.get(key)!r}'
              for key in vanilla if vanilla[key] != horizon.get(key)]
    if differ:
        raise AssertionError(f'{len(differ)} of {len(vanilla)} differ:\n' + '\n'.join(differ))
    lab.write_json(build / 'report.json', dict(schema=1, minecraft=lock['minecraft']['version'],
                                               platform=platform.platform(), cases=len(vanilla), scope=scope))
    print(f'{name}: {len(vanilla)} answers identical')


def main(name, script, setup, scope):
    try:
        run(name, script, setup, scope)
    except AssertionError as error:
        sys.exit(f'{name}: {error}')
