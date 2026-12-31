#!/usr/bin/env python3
"""Replay a game's decoration order on the CPU and compare every block with the save the game made.

Decoration depends on the order chunks are decorated in, and that order on how far loading got before the
player moved, so two games of one seed can differ, with GPU Chunk Loading or without. This tells such a
difference from a wrong chunk: run a game with HORIZON_DECORATION_LOG=order.log, stop it, and the CPU generator
(world_probe chunk_dump, which the chunk generation harnesses hold against vanilla) decorates the same chunks in the
same order. What still differs is what the running game changed (post-processing, ticks) or a bug: replay
a game with the GPU off to see the first kind.

Exits with 0 when everything compared is the same, 1 for a difference, 2 when chunks to compare are missing.

usage: decoration_replay.py ORDER.log SAVE --probe target/fast/examples/world_probe --seed 1234
"""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor
from itertools import repeat
from pathlib import Path

try:
    from . import anvil_dump
    from . import test_chunk_generation_parity as cg
except ImportError:
    import anvil_dump
    import test_chunk_generation_parity as cg


def read_log(path):
    """{streamer: [(x, z), ...]} in decoration order."""
    orders = defaultdict(list)
    for line in Path(path).read_text().splitlines():
        streamer, kind, *rest = line.split()
        if kind == 'd':
            orders[int(streamer)].append((int(rest[0]), int(rest[1])))
    return orders


def pick(log, orders, streamer):
    """The order of one streamer. Each level has at least one, and a log doesn't say which level is whose."""
    if streamer is None and len(orders) == 1:
        return next(iter(orders.values()))
    if streamer not in orders:
        found = ', '.join(f'{n}: {len(o)} chunks from {o[0]}' for n, o in sorted(orders.items()))
        sys.exit(f'{log}: choose the level\'s streamer with --streamer ({found or "no decorations"})')
    return orders[streamer]


def groups(order):
    """The chunks that can touch each other, each group in order."""
    left, found = set(order), []
    while left:
        queue = [left.pop()]
        group = set(queue)
        while queue:
            x, z = queue.pop()
            for n in [(x + dx, z + dz) for dx in range(-2, 3) for dz in range(-2, 3)]:
                if n in left:
                    left.remove(n)
                    group.add(n)
                    queue.append(n)
        found.append(group)
    return [[c for c in order if c in g] for g in found]


def state_keys():
    """Each state's name and properties, and each block's default properties: a save leaves those out."""
    facts = json.loads((cg.RESOURCES / 'facts.json').read_text())
    states = [(s[4]['id'].removeprefix('minecraft:'), s[4].get('properties', {})) for s in facts['states']]
    defaults = dict(states[number] for number in facts['defaults'].values())
    return [(name, tuple(sorted(properties.items()))) for name, properties in states], defaults


def palette_key(entry, defaults):
    entry = {'id': entry} if isinstance(entry, str) else entry
    entry = {'id': entry['']} if '' in entry else entry
    name = (entry.get('id') or entry['Name']).removeprefix('minecraft:')
    properties = entry.get('properties') or entry.get('Properties') or {}
    return name, tuple(sorted({**defaults[name], **properties}.items()))


def saved_region(job):
    """{(x, z): (status, {y: 4096 state keys}, block entities, ticks)} of the wanted chunks of one region file."""
    path, wanted, defaults = job
    out = {}
    for _, data in anvil_dump.region_payloads(path):
        root = anvil_dump.plain(anvil_dump.read_named(data), True)
        root = root[1] if isinstance(root, tuple) else root
        pos = int(root['xPos']), int(root['zPos'])
        if pos not in wanted:
            continue
        sections = {}
        for section in root['sections']:
            states = section.get('block_states')
            if not states:
                continue
            palette = [palette_key(e, defaults) for e in states['palette']]
            if 'data' not in states:
                cells = palette[:1] * 4096
            else:
                bits = max(4, (len(palette) - 1).bit_length())
                per, mask = 64 // bits, (1 << bits) - 1
                longs = [int(v) & (1 << 64) - 1 for v in states['data']]
                cells = [palette[longs[i // per] >> i % per * bits & mask] for i in range(4096)]
            sections[int(section['Y'])] = cells
        entities = {(int(e['x']), int(e['y']), int(e['z'])): str(e['id']) for e in root.get('block_entities', [])}
        ticks = Counter((str(t['i']), int(t['x']), int(t['y']), int(t['z'])) for key in ('block_ticks', 'fluid_ticks') for t in root.get(key, []))
        out[pos] = str(root.get('status') or root.get('Status')), sections, entities, ticks
    return out


def compare_group(job):
    number, order, args, wanted = job
    cg.RESOURCES = args.resources
    xs, zs = [c[0] for c in order], [c[1] for c in order]
    rect = f'{min(xs) - 1},{min(zs) - 1},{max(xs) + 1},{max(zs) + 1}'
    regions = {(x >> 5, z >> 5) for x, z in wanted}
    folder = Path(args.save) / args.regions
    keys, defaults = state_keys()
    saved = {}
    for x, z in regions:
        path = folder / f'r.{x}.{z}.mca'
        if path.exists():
            saved.update(saved_region((path, wanted, defaults)))
    with tempfile.TemporaryDirectory(dir=args.scratch) as scratch:
        listed, out = Path(scratch) / 'order', Path(scratch) / 'dump'
        listed.write_text(''.join(f'{x} {z}\n' for x, z in order))
        with open(out, 'w') as handle:
            env = dict(os.environ, HORIZON_ORDER=str(listed), HORIZON_PHASE='full')
            subprocess.run([args.probe, 'chunk_dump', str(cg.RESOURCES), str(args.seed), args.dimension, rect], stdout=handle, env=env, check=True)
        replayed = cg.parse(out)
    air = ('air', ())
    counts, kinds, examples = Counter(), Counter(), []
    for pos in sorted(wanted):
        if pos not in saved:
            counts['not in the save'] += 1
            continue
        status, sections, entities, ticks = saved[pos]
        kind = 'proto' if status != 'minecraft:full' else 'full'
        made = replayed[pos]
        counts[f'{kind} chunks'] += 1
        differing = 0
        for y, row in made['y'].items():
            cells = sections.get(y >> 4)
            here = cells[(y & 15) * 256 : (y & 15) * 256 + 256] if cells else repeat(air, 256)
            for i, (a, b) in enumerate(zip(row.split(' '), here, strict=True)):
                if keys[int(a)] != b:
                    differing += 1
                    kinds[kind, keys[int(a)][0], b[0]] += 1
                    if len(examples) < args.limit:
                        examples.append((kind, pos[0] * 16 + i % 16, y, pos[1] * 16 + i // 16, keys[int(a)], b))
        counts[f'{kind} blocks'] += differing
        counts[f'{kind} chunks with other blocks'] += differing > 0
        if set(made['be']) != set(entities):
            counts[f'{kind} chunks with other block entities'] += 1
        if kind == 'proto':  # A full chunk's have run.
            want = Counter()
            for line in made['t']:
                _, name, x, y, z, _ = line.split()
                want[name, int(x), int(y), int(z)] += 1
            counts['proto chunks with other ticks'] += want != ticks
            counts['proto ticks'] += sum(want.values())
    return number, rect, len(order), counts, kinds, examples


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('log', help='a log, or those of each launch of the world, with commas between')
    parser.add_argument('save')
    parser.add_argument('--streamer', help='which streamer of the log to replay, or of each log, with commas between; needed when a log has several')
    parser.add_argument('--probe', required=True, help='the built world_probe example')
    parser.add_argument('--seed', type=int, required=True)
    parser.add_argument('--dimension', default='overworld')
    parser.add_argument('--regions', default='dimensions/minecraft/overworld/region')
    parser.add_argument('--resources', type=Path, default=cg.RESOURCES, help='the prepared client resources')
    parser.add_argument('--scratch', help='folder for the dumps')
    parser.add_argument('--limit', type=int, default=8, help='examples shown for each area')
    args = parser.parse_args()
    order, logs = [], args.log.split(',')
    streamers = [int(n) for n in args.streamer.split(',')] if args.streamer else [None] * len(logs)
    if len(streamers) != len(logs):
        parser.error('--streamer needs a number for each log')
    for log, streamer in zip(logs, streamers, strict=True):
        order += pick(log, read_log(log), streamer)
    times = Counter(order)
    twice = {c for c, n in times.items() if n > 1}
    print(f'{len(times)} chunks decorated, {len(twice)} more than once')
    jobs = []
    for number, group in enumerate(groups(list(dict.fromkeys(order)))):
        # Whole ones only: every chunk that writes into them is in the log, once.
        around = [(dx, dz) for dx in (-1, 0, 1) for dz in (-1, 0, 1)]
        wanted = {(x, z) for x, z in group if all(times[x + dx, z + dz] == 1 for dx, dz in around)}
        if wanted:
            jobs.append((number, group, args, wanted))
    total = Counter()
    with ProcessPoolExecutor(max_workers=min(4, len(jobs) or 1)) as pool:
        for number, rect, size, counts, kinds, examples in pool.map(compare_group, jobs):
            print(f'area {number} ({rect}, {size} decorated):', dict(counts))
            for kind, n in kinds.most_common(10):
                print('   ', n, *kind)
            for example in examples:
                print('    e.g.', *example)
            total += counts
    if any(n for name, n in total.items() if name.endswith(' blocks') or ' with other ' in name):
        sys.exit(1)
    if total['not in the save'] or not total['proto chunks'] + total['full chunks']:
        print(f'incomplete: {total["proto chunks"] + total["full chunks"]} chunks compared, {total["not in the save"]} not in the save')
        sys.exit(2)


if __name__ == '__main__':
    main()
