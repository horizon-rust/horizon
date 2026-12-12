#!/usr/bin/env python3
"""Creative item drop from a dead player's inventory screen, before and after body removal."""

import platform
import subprocess
import sys

try:
    from . import lab, test_locator_bar_parity as locator
except ImportError:
    import lab
    import test_locator_bar_parity as locator

NAME = 'dead-player-packets-parity'
locator.PROPERTIES = dict(locator.PROPERTIES, gamemode='creative')
locator.PLAYERS = ['Alice', 'Bob']
locator.STEP_TICKS = 5

SCRIPT = [
    ('setup', [], [
        'join Alice',
        'join Bob',
        'fly Alice on',
        'fly Bob on',
        'cmd Alice tp @s 0.5 100 0.5',
        'cmd Bob tp @s 2.5 100 0.5',
        'players on',
        'spawns on',
    ]),
    ('death', ['kill Bob'], []),
    ('before-removal', [], ['creative-drop Bob -1 minecraft:diamond 1']),
    *[('wait', [], []) for _ in range(4)],
    ('after-removal', [], ['creative-drop Bob -1 minecraft:diamond 1']),
    ('cleanup', [], ['spawns off', 'respawn Bob']),
]


def shown(lines):
    return [
        line for line in lines
        if len(parts := line.split(" ", 3)) >= 3
        and ((parts[1] in ("step=before-removal", "step=after-removal") and parts[2] in ("spawn", "swing")) or ("remove Bob" in line))
    ]


def check(vanilla):
    before_spawn = [l for l in vanilla if "step=before-removal spawn minecraft:item" in l]
    after_spawn = [l for l in vanilla if "step=after-removal spawn minecraft:item" in l]
    before_swing = [l for l in vanilla if "step=before-removal swing Bob " in l]
    after_swing = [l for l in vanilla if "step=after-removal swing Bob" in l]
    removed = [l for l in vanilla if "remove Bob" in l]
    if not before_spawn or not after_spawn: return "expected dropped item entity spawns both before and after body removal"
    if not removed: return "expected Bob entity removal between before-removal and after-removal drops"
    if not before_swing: return "expected observer arm-swing packet before body removal"
    if after_swing: return "expected no observer arm-swing packet after body removal"
    return None


def main():
    lock, build, vanilla_server, horizon_server, client = locator.sides(NAME)
    report = build / 'report.json'
    world = locator.generate_world(vanilla_server, build)
    locator.SCRIPT = SCRIPT
    vanilla_raw = locator.run_side('vanilla', vanilla_server, client, build, world)
    horizon_raw = locator.run_side('horizon', horizon_server, client, build, world)
    errors = [l for l in vanilla_raw + horizon_raw if ' error ' in f' {l} ' or 'disconnected' in l]
    vanilla, horizon = shown(vanilla_raw), shown(horizon_raw)
    why = check(vanilla)
    if why:
        raise AssertionError(why)
    if errors or vanilla != horizon:
        import difflib
        diff = '\n'.join(difflib.unified_diff(vanilla, horizon, 'vanilla', 'horizon', n=1, lineterm=''))
        raise AssertionError(
            f'{len(errors)} errors, transcripts differ (see {build}/vanilla.txt and horizon.txt):\n'
            + '\n'.join(errors[:10]) + '\n' + diff[:6000]
        )
    lab.write_json(report, dict(
        schema=1,
        minecraft=lock['minecraft']['version'],
        platform=platform.platform(),
        java=subprocess.check_output(['java', '--version'], text=True).splitlines()[0],
        lines=len(vanilla),
        output_sha256=lab.digest(build / 'horizon.txt', 'sha256'),
        scope='Creative item drop (SetCreativeModeSlot with slot < 0) by a dead player before and after body removal.',
    ))
    print(f'dead player packets: {len(vanilla)} lines identical')


if __name__ == '__main__':
    try:
        main()
    except AssertionError as error:
        sys.exit(f'{NAME}: {error}')
