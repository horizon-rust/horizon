"""Live vanilla F3+1 reference. Run inside a private virtual display with --assets PATH."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import queue
import tempfile
import threading
import time

import lab
from integration_env import game_environment
import oracle_harness
from state_dump import Server
import vanilla_client as client

ORACLE = 'VanillaClientTickProfilerOracle'
BUILD = lab.LOCAL / 'tick-oracle'


def launch(args, scratch):
    jar, *libs = client.classpath()
    lock, _ = lab.config()
    if lab.digest(jar, 'sha1') != lock['minecraft']['client_sha1']:
        raise ValueError('client.jar does not match research-lock.json')
    classes, _, _ = oracle_harness.compile_oracle(
        BUILD, ORACLE, {'client': jar}, libs, lock['minecraft']['java_major'])
    client.write_options(scratch, dict(renderDistance=args.render, simulationDistance=args.simulation,
                                       maxFps=15, enableVsync='false', graphicsMode=0, mipmapLevels=0))
    command = client.command(argparse.Namespace(game_dir=scratch, assets=args.assets.resolve(),
        name='Oracle', width=640, height=480, heap='1408m', join=args.join, world=None, backend=None, lan_port=None))
    cp = command.index('-cp') + 1
    command[cp] = str(classes) + os.pathsep + command[cp]
    command[cp + 1] = 'dev.horizonlab.parity.' + ORACLE
    command[1:1] = ['-XX:ActiveProcessorCount=2', '-XX:TieredStopAtLevel=1']
    env = client.environment()
    return client.spawn(command, scratch, game_environment(env, scratch))


def scenarios(rpc, args):
    def state():
        return json.loads(rpc('status'))

    def advance(ticks):
        start = state()['tick']
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            if state()['tick'] >= start + ticks:
                return
        raise TimeoutError('client ticks stopped')

    def commands(*lines):
        for line in lines:
            if rpc('/' + line) != 'sent':
                raise RuntimeError(line)
        advance(15)

    def sample(name, reset=True):
        if reset:
            rpc('off')
            advance(4)
            if state()['chart']:
                raise RuntimeError('collector did not stop')
            rpc('on')
        advance(20)
        row = json.loads(rpc('read'))
        if not row['chart'] or not row.get('counts'):
            raise RuntimeError(f'missing collection for {name}: {row}')
        row['scenario'] = name
        if name == 'ship' and not row['elytra']:
            raise AssertionError('Client never received the framed Elytra')
        if name == 'wall' and not row.get('wall'):
            raise AssertionError('Fixture wall missing')
        print(json.dumps(row), flush=True)

    if not args.join:
        deadline = time.monotonic() + 600
        while rpc('status') == 'loading':
            if time.monotonic() > deadline:
                raise TimeoutError('title screen')
        if rpc('create') != 'created':
            raise RuntimeError('world creation failed')
    deadline = time.monotonic() + 600
    while time.monotonic() < deadline:
        if rpc('status').startswith('{'):
            break
    else:
        raise TimeoutError('waiting for client world')
    advance(30)
    commands('gamemode creative', 'gamerule minecraft:spawn_mobs false',
             'tp @s 8 81 0 0 0', 'fill 3 79 -2 15 79 12 purpur_block',
             'fill 6 80 -1 10 80 1 purpur_block')
    commands('fill 8 79 7 72 79 8 purpur_block', 'tp @s 8 81 0 0 0')
    sample('empty')
    for block in ['chest', 'trapped_chest', 'ender_chest', 'red_shulker_box', 'spawner',
                  'trial_spawner', 'barrel', 'furnace', 'air']:
        commands('setblock 8 80 8 ' + block)
        sample(block)
    commands('setblock 8 80 8 chest', 'setblock 10 80 8 ender_chest',
             'setblock 12 80 8 shulker_box', 'summon shulker 14 80 8 {NoAI:1b}',
             'summon armor_stand 5 80 8', 'summon zombie 6 80 8 {NoAI:1b,Invulnerable:1b,PersistenceRequired:1b}')
    sample('city')
    commands('fill 7 80 10 11 83 10 purpur_block',
             'summon item_frame 8 82 9 {Facing:2b,Fixed:1b,Item:{id:"minecraft:elytra",count:1}}',
             'summon glow_item_frame 10 82 9 {Facing:2b,Fixed:1b}')
    sample('ship')
    commands('tp @s 8 81 0 180 0')
    sample('behind')
    commands('fill 2 80 4 16 86 4 obsidian', 'tp @s 8 81 0 0 0')
    sample('wall')
    for distance in [63, 64, 65, 79, 80, 81, 87, 88, 95, 96, 97, 98, 99, 102, 103, 104, 112, 119, 120, 128]:
        if distance in (64, 95, 128):
            commands(f'fill {8 + distance} 79 7 {56 + distance} 79 8 purpur_block')
        commands(f'tp @s {8 + distance} 81 8 90 0')
        advance(25)
        sample(f'east-{distance}')
        if distance == 88 and not args.join:
            for setting in ['simulation 7', 'render 3', f'render {args.render}', f'simulation {args.simulation}']:
                rpc(setting)
                advance(80)
                sample('east-88-' + setting.replace(' ', '-'))
    commands('tp @s 328 81 8 90 0')
    advance(50)
    sample('unloaded')
    commands('tp @s 8 81 0 0 0')
    advance(50)
    sample('returned')
    commands('kill @e[type=!player,distance=..24]', 'fill 7 80 8 13 80 8 air')
    sample('removed-accumulated', False)
    sample('removed-settled', False)
    sample('removed-reset')
    if not args.join:
        # Keep these isolated from the shared distance sweep. A frozen world clock
        # cannot be used to wait for client ticks, so observe the live parent.
        commands('setblock 8 80 8 spawner{RequiredPlayerRange:1s}',
                 'summon armor_stand 8 80 7 {Passengers:[{id:"minecraft:shulker",NoAI:1b}]}')
        sample('eligibility-mounted')
        commands('ride @e[type=shulker,limit=1,sort=nearest] dismount')
        sample('eligibility-dismounted')
        rpc('off')
        advance(5)
        rpc('/tick freeze')
        deadline = time.monotonic() + 60
        while state()['running']:
            if time.monotonic() > deadline:
                raise TimeoutError('tick freeze')
        rpc('on')
        while time.monotonic() < deadline:
            row = json.loads(rpc('read'))
            if row.get('counts', {}).get('root.tick.entities', 0) >= 20:
                row['scenario'] = 'eligibility-frozen'
                print(json.dumps(row), flush=True)
                break
        else:
            raise TimeoutError('frozen profiler')
        rpc('/tick unfreeze')


@contextmanager
def reference_server(args, root):
    if not args.dedicated:
        yield None
        return
    port = lab.free_port()
    folder = root / 'server'
    folder.mkdir()
    jar = lab.GAME / 'jars/server.jar'
    lock, _ = lab.config()
    if lab.digest(jar, 'sha1') != lock['minecraft']['server_sha1']:
        raise ValueError('server.jar does not match research-lock.json')
    (folder / 'eula.txt').write_text('eula=true\n')
    (folder / 'server.properties').write_text(
        f'server-ip=127.0.0.1\nserver-port={port}\nonline-mode=false\nenforce-secure-profile=false\n'
        f'view-distance={args.render}\nsimulation-distance={args.simulation}\n'
        'level-type=minecraft:flat\ngenerate-structures=false\nlevel-seed=42\ngamemode=creative\n'
        'spawn-protection=0\nmax-tick-time=-1\n')
    (folder / 'ops.json').write_text(json.dumps([dict(uuid=str(lab.offline_uuid('Oracle')),
                                                    name='Oracle', level=4, bypassesPlayerLimit=True)]))
    server = Server(['java', '-XX:ActiveProcessorCount=2', '-XX:TieredStopAtLevel=1', '-Xmx640m', '-jar', jar, 'nogui'],
                    folder, game_environment(os.environ, folder))
    try:
        server.wait_for('Done (')
        yield f'127.0.0.1:{port}'
    finally:
        server.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--assets', required=True, type=Path)
    parser.add_argument('--dedicated', action='store_true', help='Use a temporary loopback vanilla server')
    parser.add_argument('--accept-eula', action='store_true', help='Confirm acceptance of the Minecraft EULA')
    parser.add_argument('--render', type=int, default=6)
    parser.add_argument('--simulation', type=int, default=5)
    args = parser.parse_args()
    if args.dedicated and not args.accept_eula:
        parser.error('--dedicated requires --accept-eula')
    with tempfile.TemporaryDirectory() as tmp, reference_server(args, Path(tmp)) as join:
        args.join = join
        process = launch(args, Path(tmp))
        replies = queue.Queue()
        log_path = BUILD / ('dedicated-client.log' if args.join else 'client.log')

        def read():
            with log_path.open('w') as log:
                for line in process.stdout:
                    log.write(line)
                    log.flush()
                    if 'ORACLE ' in line:
                        replies.put(line.split('ORACLE ', 1)[1].strip())
            replies.put(None)

        threading.Thread(target=read, daemon=True).start()

        def rpc(line):
            threading.Event().wait(0.12)
            process.stdin.write(line + '\n')
            process.stdin.flush()
            reply = replies.get(timeout=600)
            if reply is None:
                raise RuntimeError(f'Client stopped. See {log_path}')
            return reply

        try:
            scenarios(rpc, args)
            rpc('quit')
            if process.wait(timeout=60):
                raise RuntimeError(f'Client exit {process.returncode}. See {log_path}')
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()


if __name__ == '__main__':
    main()
