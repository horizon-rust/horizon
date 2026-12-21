"""Random AppleSkin cases for test_appleskin_parity.py, one generator for the whole port.

Each case is one food in one set of hands: the stack's `minecraft:food` and
`minecraft:consumable` components, the player's health and hunger, the HUD's tick and size, and
the client ticks whose flash alpha is sampled. The Java oracle
(`mods/horizon/src/test/java/dev/horizonlab/parity/AppleSkinOracle.java`) runs AppleSkin
26.3's own formulas over it; `extras/mods/appleskin/tests/parity.rs` runs the port's over the
same numbers.
"""

# The effects AppleSkin treats specially: `isRotten` reads a HARMFUL category, and the
# estimated health counts a REGENERATION entry's ticks.
HARMFUL = ['minecraft:poison', 'minecraft:wither', 'minecraft:hunger', 'minecraft:instant_damage']
BENEFICIAL = ['minecraft:speed', 'minecraft:night_vision', 'minecraft:absorption']


def effects(rng):
    groups = []
    for _ in range(rng.choice([0, 0, 1, 1, 2])):
        group = []
        for _ in range(rng.choice([1, 1, 2])):
            if rng.random() < 0.35:
                group.append({
                    'id': 'minecraft:regeneration',
                    'duration': rng.choice([1, 20, 50, 100, 900, 2001, 100000]),
                    'amplifier': rng.choice([0, 0, 1, 2, 3, 4]),
                })
            else:
                group.append({
                    'id': rng.choice(HARMFUL + BENEFICIAL),
                    'duration': rng.choice([20, 200]),
                    'amplifier': 0,
                })
        groups.append(group)
    return groups


def case(rng, n):
    max_health = rng.choice([20.0, 20.0, 6.0, 33.0, 40.0, 100.0])
    return {
        'kind': 'food',
        # The food component, and the values a `FoodValuesEvent` listener could have changed
        # (the port publishes no such event, so both are the default here).
        'nutrition': rng.choice([-2, -1, 0, 1, 2, 3, 4, 5, 6, 8, 10, 20, 21, 40]),
        'food_saturation': rng.choice([0.0, 0.4, 0.6, 1.2, 2.4, 5.0, 6.0, 12.8, 20.0, -0.6, -2.0]),
        'always_eat': rng.random() < 0.2,
        'effects': effects(rng),
        # The player: `isHurt` (health below the maximum, alive), food data and exhaustion.
        'health': rng.choice([max_health, 1.0, 0.0, 3.5, round(rng.uniform(0.5, max_health), 2)]),
        'max_health': max_health,
        'absorption': rng.choice([0.0, 0.0, 4.0, 3.5, 17.0, 40.0]),
        'food': rng.choice([0, 1, 5, 9, 17, 18, 19, 20]),
        # A saturation below about 1e-7 would make the regeneration simulation step by a
        # fraction of a tick's exhaustion: AppleSkin's own `(int) Math.ceil(...)` saturates at
        # `Integer.MAX_VALUE` there and the loop outlives any test, so neither side sees one.
        'saturation': rng.choice([0.0, 1e-3, 0.05, 0.5, 3.0, 5.0, 6.0, 12.8, 20.0]),
        'exhaustion': rng.choice([0.0, 0.01, 3.9, 4.0, 4.0000005, 6.0, 99.0, 100000.0]),
        'natural_regeneration': rng.random() < 0.8,
        'show_vanilla_animations': rng.random() < 0.8,
        # The HUD frame: `Hud.tickCount`, the screen in GUI pixels, and hardcore hearts.
        'tick': rng.choice([0, 1, 7, 200, 12345, 999999]),
        'width': rng.choice([320, 427, 480, 640, 961]),
        'height': rng.choice([240, 255, 270, 360, 501]),
        'hardcore': rng.random() < 0.2,
        # `maxHudOverlayFlashAlpha` and the client ticks whose alpha is sampled.
        'max_flash_alpha': rng.choice([0.65, 0.0, 0.25, 1.0]),
        'flash_ticks': sorted(rng.sample(range(0, 40), rng.randint(1, 6))),
        'index': n,
    }
