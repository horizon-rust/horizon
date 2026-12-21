#!/usr/bin/env python3
"""Compare the AppleSkin port with AppleSkin 26.3's own arithmetic.

`mods/horizon/src/test/java/dev/horizonlab/parity/AppleSkinOracle.java` copies AppleSkin's
formulas out of its sources (`FoodHelper.getEstimatedHealthIncrement` and its regeneration
simulation, `HUDOverlayHandler.OffsetsCache.generate` and the flash's triangle wave,
`TooltipOverlayHandler.FoodOverlay`'s measurements, `DebugInfoHudEntry`'s line) and runs them
over the generated cases; `extras/mods/appleskin/tests/parity.rs` runs the port's functions over
the same cases. The two answer lists must agree exactly: every float travels as the hex of its
bits, so a different rounding is a difference.

The cases (`tools/appleskin_parity_cases.py`) cover food that restores nothing, ordinary food
and modded food beyond a full bar, rotten and beneficial effects, saturation from zero to above
the hunger bar, exhaustion from zero through the 4.0 cliff, health from zero (dead) to the
maximum, impossible maxima (100 absorption hearts) and the HUD's tick, size and hardcore flag.

Needs a JDK and cargo only; no game jars, since AppleSkin's formulas take plain numbers.

  test_appleskin_parity.py [--count N] [--detail N]
"""
import argparse
import json
import os
import subprocess
import sys

try:
    from . import lab
    from .appleskin_parity_cases import case as make_case
except ImportError:
    import lab
    from appleskin_parity_cases import case as make_case

PARITY = lab.ROOT / 'mods/horizon/src/test/java/dev/horizonlab/parity'


def hexbits(value):
    """A float as the hex of its 32-bit pattern, the one form both sides compare exactly."""
    import struct
    return '%08x' % struct.unpack('<I', struct.pack('<f', value))[0]


def effect_spec(effects):
    if not effects:
        return '-'
    return '/'.join(
        ','.join('%s:%d:%d' % (e['id'], e['duration'], e['amplifier']) for e in group)
        for group in effects)


def line(case):
    return ' '.join([
        'index=%d' % case['index'],
        'nutrition=%d' % case['nutrition'],
        'saturation=' + hexbits(case['food_saturation']),
        'always=%d' % (1 if case['always_eat'] else 0),
        'health=' + hexbits(case['health']),
        'maxhealth=' + hexbits(case['max_health']),
        'absorption=' + hexbits(case['absorption']),
        'food=%d' % case['food'],
        'player_sat=' + hexbits(case['saturation']),
        'exh=' + hexbits(case['exhaustion']),
        'naturalregen=%d' % (1 if case['natural_regeneration'] else 0),
        'animations=%d' % (1 if case['show_vanilla_animations'] else 0),
        'tick=%d' % case['tick'],
        'width=%d' % case['width'],
        'height=%d' % case['height'],
        'hardcore=%d' % (1 if case['hardcore'] else 0),
        'maxflash=' + hexbits(case['max_flash_alpha']),
        'flashticks=%s' % (','.join(map(str, case['flash_ticks'])) or '-'),
        'effects=' + effect_spec(case['effects']),
    ])


def tokens(text):
    out = {}
    for token in text.split():
        key, _, value = token.partition('=')
        out[key] = value
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--count', type=int, default=600)
    parser.add_argument('--detail', type=int, default=3)
    args = parser.parse_args()
    import random
    rng = random.Random(0x41504C45)
    cases = [make_case(rng, n) for n in range(args.count)]
    build = lab.LOCAL / 'appleskin-parity'
    build.mkdir(parents=True, exist_ok=True)
    inputs = build / 'inputs.txt'
    inputs.write_text(''.join(line(case) + '\n' for case in cases))

    def run(command, name, env=None):
        with (build / (name + '.log')).open('w') as log:
            result = subprocess.run([str(part) for part in command], cwd=lab.ROOT, timeout=3600,
                                    stdout=log, stderr=subprocess.STDOUT, env=env)
        if result.returncode:
            print((build / (name + '.log')).read_text()[-4000:])
            sys.exit(f'{name} failed')

    classes = build / 'classes'
    classes.mkdir(exist_ok=True)
    run(['javac', '--release', '21', '-nowarn', '-d', classes, PARITY / 'AppleSkinOracle.java'],
        'compile-java')
    vanilla = build / 'appleskin.txt'
    run(['java', '-cp', classes, 'dev.horizonlab.parity.AppleSkinOracle', inputs, vanilla], 'oracle')
    rust = build / 'port.txt'
    env = dict(os.environ)
    env['APPLESKIN_PARITY_INPUTS'] = str(inputs)
    env['APPLESKIN_PARITY_OUTPUT'] = str(rust)
    run(['cargo', 'test', '--quiet', '-p', 'horizon-appleskin', '--test', 'parity'], 'rust', env)

    expected = vanilla.read_text().splitlines()
    actual = rust.read_text().splitlines()
    if len(expected) != len(actual):
        sys.exit(f'{len(expected)} AppleSkin answers, {len(actual)} from the port')
    bad = []
    for want, got in zip(expected, actual):
        a, b = tokens(want), tokens(got)
        differing = sorted(key for key in a.keys() | b.keys() if a.get(key) != b.get(key))
        if differing:
            bad.append((a.get('index'), differing, {k: a.get(k) for k in differing},
                        {k: b.get(k) for k in differing}))
    for index, keys, want, got in bad[:args.detail]:
        print(f'MISMATCH case {index} in {", ".join(keys)}')
        for key in keys:
            print(f'   {key}: AppleSkin {want.get(key)}  port {got.get(key)}')
    print(f'{len(cases) - len(bad)}/{len(cases)} AppleSkin cases match; {len(bad)} differ')
    if bad:
        sys.exit(1)
    print('appleskin parity ok')


if __name__ == '__main__':
    main()
