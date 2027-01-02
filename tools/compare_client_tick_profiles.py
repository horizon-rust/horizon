"""Compare two client_tick_profiler_fixture JSONL streams for the controlled fixture types.

The reference is always the live client. Ignore elapsed time, unrelated ambient spawns and
frame count. A fresh single-instance ticker should run once per parent tick. Accumulation
samples are compared by presence and by whether counts stop advancing after removal.
"""
import argparse
import json
from pathlib import Path

ENTITIES = ('player item_frame glow_item_frame shulker armor_stand zombie painting ender_dragon '
            'tnt falling_block arrow spectral_arrow trident snowball egg ender_pearl small_fireball '
            'fireball dragon_fireball llama_spit wind_charge breeze_wind_charge shulker_bullet '
            'wither_skull firework_rocket end_crystal area_effect_cloud evoker_fangs fishing_bobber '
            'lightning_bolt eye_of_ender text_display block_display item_display ominous_item_spawner '
            'minecart chest_minecart hopper_minecart furnace_minecart tnt_minecart '
            'command_block_minecart spawner_minecart oak_boat spruce_boat birch_boat jungle_boat '
            'acacia_boat dark_oak_boat mangrove_boat cherry_boat pale_oak_boat bamboo_raft '
            'oak_chest_boat spruce_chest_boat birch_chest_boat jungle_chest_boat acacia_chest_boat '
            'dark_oak_chest_boat mangrove_chest_boat cherry_chest_boat pale_oak_chest_boat '
            'bamboo_chest_raft').split()
BLOCKS = 'chest trapped_chest ender_chest shulker_box mob_spawner trial_spawner barrel furnace spawner'.split()
TYPES = set(ENTITIES + BLOCKS)
PARENTS = ('root.tick.entities', 'root.tick.blockEntities')
HISTORY = ('removed-accumulated', 'removed-settled')


def read(path, require_full=True):
    rows = {}
    for line in path.read_text().splitlines():
        row = json.loads(line)
        name = row['scenario']
        if name in rows or not row['chart']:
            raise ValueError(f'{path}: duplicate or inactive sample {name}')
        rows[name] = row
    if require_full:
        for name in ['empty', 'chest', 'trapped_chest', 'ender_chest', 'red_shulker_box', 'spawner',
                     'trial_spawner', 'barrel', 'furnace', 'air', 'city', 'ship', 'behind', 'wall',
                     'east-63', 'east-64', 'east-65', 'east-88', 'east-96', 'east-120',
                     'unloaded', 'returned', *HISTORY, 'removed-reset']:
            if name not in rows:
                raise ValueError(f'{path}: missing {name}')
        if not rows['ship']['elytra'] or not rows['wall']['wall'] or rows['unloaded']['loaded']:
            raise ValueError(f'{path}: invalid ship, wall or unload fixture')
        if rows['behind']['yaw'] % 360 != 180 or rows['wall']['yaw'] % 360 != 0:
            raise ValueError(f'{path}: camera rotation failed')
        for name, row in rows.items():
            if name.startswith('east-') and row['x'] != 8.5 + int(name.split('-')[1]):
                raise ValueError(f'{path}: teleport failed for {name}')
    return rows


def signature(rows):
    result = {}
    for name, row in rows.items():
        counts = row['counts']
        state = {key: row.get(key) for key in ('render', 'simulation', 'loaded', 'elytra', 'wall', 'fixture', 'x', 'z')}
        scopes = {}
        for parent in PARENTS:
            if counts.get(parent, 0) <= 0:
                raise ValueError(f'{name}: missing parent {parent}')
        for path, count in counts.items():
            parent, _, kind = path.rpartition('.')
            if not kind.startswith('minecraft:') or kind.removeprefix('minecraft:') not in TYPES:
                continue
            if name == 'removed-settled':
                scopes[path] = 'stopped' if count == rows[HISTORY[0]]['counts'].get(path) else 'advanced'
            elif name == 'removed-accumulated':
                scopes[path] = 'retained'
            elif count == counts.get(parent):
                scopes[path] = 'once per parent'
            else:
                scopes[path] = 'partial or multiple'
        result[name] = (state, scopes)
    return result


def compare_horizon(vanilla_path, candidate_path):
    """Compare real Horizon Game dispatch spans with matching recorded vanilla cases."""
    vanilla = read(vanilla_path)
    candidate = read(candidate_path, require_full=False)
    if not candidate:
        raise SystemExit(f'{candidate_path}: no Horizon fixture rows')
    errors = []
    for name, row in candidate.items():
        if name not in vanilla:
            errors.append(f'{name}: no recorded vanilla case')
            continue
        expected_counts = vanilla[name]['counts']
        actual_counts = row['counts']
        for parent in PARENTS:
            if expected_counts.get(parent, 0) <= 0 or actual_counts.get(parent, 0) <= 0:
                errors.append(f'{name}: missing profiler parent {parent}')
        expected = {
            path for path in expected_counts
            if path.rpartition('.')[0] in PARENTS
            and path.rpartition('.')[2].startswith('minecraft:')
            and path.rpartition('.')[2].removeprefix('minecraft:') in TYPES
        }
        actual = {
            path for path in actual_counts
            if path.rpartition('.')[0] in PARENTS
            and path.rpartition('.')[2].startswith('minecraft:')
            and path.rpartition('.')[2].removeprefix('minecraft:') in TYPES
        }
        for path in sorted(expected ^ actual):
            errors.append(f'{name}: vanilla {"has" if path in expected else "lacks"} {path}; '
                          f'Horizon {"has" if path in actual else "lacks"} it')
        # Fresh controlled samples span different numbers of ticks. Compare
        # visits per parent exactly, without rounding or comparing wall times.
        for path in sorted(expected & actual):
            parent = path.rpartition('.')[0]
            if expected_counts.get(parent, 0) <= 0 or actual_counts.get(parent, 0) <= 0:
                continue
            if actual_counts[path] * expected_counts[parent] != expected_counts[path] * actual_counts[parent]:
                errors.append(f'{name}: {path} visits per parent: vanilla '
                              f'{expected_counts[path]}/{expected_counts[parent]}, '
                              f'Horizon {actual_counts[path]}/{actual_counts[parent]}')
    if errors:
        raise SystemExit('\n'.join(errors))
    print(f'{len(candidate)} Horizon client tick profiler scenarios match recorded vanilla scope paths')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('vanilla', type=Path)
    parser.add_argument('candidate', type=Path)
    parser.add_argument('--cross-mode', action='store_true',
                        help='Compare common singleplayer and dedicated cases without integrated-only scenarios')
    parser.add_argument('--horizon-focused', action='store_true',
                        help='Compare a subset of actual Horizon dispatch traces with matching vanilla scenarios')
    args = parser.parse_args()
    if args.horizon_focused:
        compare_horizon(args.vanilla, args.candidate)
        return
    vanilla = signature(read(args.vanilla))
    candidate = signature(read(args.candidate))
    if args.cross_mode:
        for results in (vanilla, candidate):
            for name in list(results):
                if name.startswith(('east-88-render-', 'east-88-simulation-', 'eligibility-')):
                    del results[name]
    missing = vanilla.keys() ^ candidate.keys()
    if missing:
        raise SystemExit(f'Different scenarios: {sorted(missing)}')
    errors = []
    for name, (state, scopes) in vanilla.items():
        other, actual = candidate[name]
        if state != other:
            errors.append(f'{name}: incomparable fixture state {state} vs {other}')
        for key in sorted(scopes.keys() | actual.keys()):
            if scopes.get(key) != actual.get(key):
                errors.append(f'{name}: {key} vanilla={scopes.get(key)} candidate={actual.get(key)}')
    if errors:
        raise SystemExit('\n'.join(errors))
    print(f'{len(vanilla)} matched client profiler scenarios')


if __name__ == '__main__':
    main()
