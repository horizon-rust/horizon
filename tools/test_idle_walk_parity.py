#!/usr/bin/env python3
"""How far idle brain mobs walk on their own, against the real server.

Walking is random, so this compares 32 mobs of each kind over 1,200 ticks instead
of each position: the mean distance, and the share of the time that they walk.
"""
import argparse
from pathlib import Path
import json
import math
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
MOBS = [('piglin', False), ('piglin', True), ('hoglin', False), ('hoglin', True), ('piglin_brute', False),
        ('zoglin', False), ('goat', False), ('goat', True), ('armadillo', False), ('armadillo', True),
        ('allay', False)]
ROUNDS, HERD, SAMPLES, STEP = 2, 16, 30, 40
# The standard error of a mean of 32 is about a twentieth of it.
TOLERANCE = 0.25
# Between two samples 40 ticks apart a pause of 30 to 60 ticks often shows as no move.
SHARE_TOLERANCE = 0.15
MOVED = 0.05
POS = re.compile(r'\[(-?[\d.E-]+)d, (-?[\d.E-]+)d, (-?[\d.E-]+)d\]')


def label(mob, baby):
    return f'baby {mob}' if baby else mob


def group(index, mob, baby):
    """A herd in a closed glass box, because allays would fly out of the loaded area."""
    x, y, z = 141_000 + 400 * index, 240, 16_000
    ops = []

    def run(*commands):
        ops.extend({'op': 'cmd', 'cmd': c, 'record': False} for c in commands)

    run(f'/forceload add {x} {z} {x + 47} {z + 47}')
    ops.append({'op': 'wait_chunks', 'chunks': [[(x >> 4) + a, (z >> 4) + b] for a in range(-1, 4) for b in range(-1, 4)]})
    run('/gamerule random_tick_speed 0', '/gamerule spawn_mobs false', '/gamerule mob_griefing false',
        '/gamerule advance_time false', '/gamerule advance_weather false', '/time set 1000', '/weather clear',
        '/difficulty hard', '/gamemode creative @s', f'/tp @s {x + 5}.5 {y + 40} {z + 5}.5',
        f'/fill {x + 1} {y - 1} {z + 1} {x + 46} {y + 8} {z + 46} glass outline',
        # A stroll's spot needs a block below it that hides what is under it.
        f'/fill {x + 1} {y - 1} {z + 1} {x + 46} {y - 1} {z + 46} grass_block')
    ops.append({'op': 'tick', 'n': 20})
    ops.append({'op': 'sync_randoms', 'uniquifier': 33147 + index, 'entity_id': 33_147_000 + 3000 * index,
                'level_seed': 33147 + index, 'player_seed': 33147 + index})
    nbt = 'PersistenceRequired:1b,IsImmuneToZombification:1b' + (',Age:-24000,IsBaby:1b' if baby else '')
    for _ in range(ROUNDS):
        # Twice: a dead mob can leave something behind.
        run('/kill @e[type=!player]')
        ops.append({'op': 'tick', 'n': 21})
        run('/kill @e[type=!player]')
        for i in range(HERD):
            run(f'/summon {mob} {x + 8 + 10 * (i % 4)} {y} {z + 8 + 10 * (i // 4)} {{Tags:["n{i}"],{nbt}}}')
        for _ in range(SAMPLES):
            ops.append({'op': 'tick', 'n': STEP})
            ops.extend({'op': 'cmd', 'cmd': f'/data get entity @n[tag=n{i}] Pos'} for i in range(HERD))
    run('/kill @e[type=!player]', f'/fill {x + 1} {y - 1} {z + 1} {x + 46} {y + 8} {z + 46} air',
        f'/forceload remove {x} {z} {x + 47} {z + 47}')
    return [f'idle walk {label(mob, baby)}', ops]


def position(line):
    text = []

    def walk(node):
        if isinstance(node, list):
            if node and isinstance(node[0], str):
                text.append(node[0])
            else:
                for child in node:
                    walk(child)

    walk(json.loads(line)['messages'])
    found = POS.search(''.join(text))
    if not found:
        raise SystemExit(f'no position in: {"".join(text)!r}')
    return float(found[1]), float(found[3])


def walks(path, count):
    """Each kind's mean horizontal distance and share of samples with a move, in script order."""
    lines = [line for line in path.read_text(encoding='utf-8').splitlines() if 'has the following entity data' in line]
    per_kind = ROUNDS * SAMPLES * HERD
    if len(lines) != count * per_kind:
        raise SystemExit(f'{path}: {len(lines)} positions, expected {count * per_kind}')
    kinds = []
    for kind in range(count):
        at = [position(line) for line in lines[kind * per_kind:(kind + 1) * per_kind]]
        steps = [math.dist(at[i], at[i + HERD]) for r in range(ROUNDS)
                 for i in range(r * SAMPLES * HERD, ((r + 1) * SAMPLES - 1) * HERD)]
        kinds.append((sum(steps) / (ROUNDS * HERD), sum(s > MOVED for s in steps) / len(steps)))
    return kinds


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--binary', type=Path)
    parser.add_argument('--only', nargs='*', help='kinds to run, such as "baby goat"')
    parser.add_argument('--work-dir', type=Path, default=ROOT / '.local/idle-walk-parity')
    args = parser.parse_args()
    chosen = [(i, m, b) for i, (m, b) in enumerate(MOBS) if not args.only or label(m, b) in args.only]
    if not chosen:
        parser.error('no such kind')
    work = args.work_dir.resolve()
    work.mkdir(parents=True, exist_ok=True)
    groups = work / 'groups.json'
    groups.write_text(json.dumps([group(*kind) for kind in chosen]), encoding='utf-8')
    command = [sys.executable, str(ROOT / 'tools/test_command_exec_parity.py'), '--groups-file', str(groups),
               '--work-dir', str(work), '--allow-gaps', '--limit', '0']
    if args.binary:
        command += ['--binary', str(args.binary.resolve())]
    code = subprocess.run(command, cwd=ROOT).returncode
    if code:
        return code
    failed = 0
    vanilla, rust = (walks(work / f'{side}.jsonl', len(chosen)) for side in ('vanilla', 'rust'))
    for (_, mob, baby), (v, v_share), (r, r_share) in zip(chosen, vanilla, rust):
        good = abs(r - v) <= TOLERANCE * v and abs(r_share - v_share) <= SHARE_TOLERANCE
        failed += not good
        print(f'{"PASS" if good else "FAIL"} {label(mob, baby):15} vanilla {v:5.1f} blocks, walking {v_share:4.0%}; '
              f'Horizon {r:5.1f} blocks, walking {r_share:4.0%}')
    print(f'{len(chosen) - failed}/{len(chosen)} kinds walk as far and as often as vanilla')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
