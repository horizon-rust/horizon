#!/usr/bin/env python3
"""What a hit that was refused still does, on a dedicated server, against vanilla's.

A vanilla dedicated server and Horizon's each serve a copy of one flat world with one player on it, and both consoles
run the same commands:

- a mob a player has hit drops experience when it dies, unless the hit was refused: an arrow an enderman dodged
  (`Enderman.hurtServer`), a weaker blow right after a stronger one (`LivingEntity.hurtServer`);
- a zoglin throws the pig its blow hurt, and not one that no blow of it can hurt (`HoglinBase.hurtAndThrowTarget`);
- a bee's sting is the cause of a player's death (`Bee.doHurtTarget`).
"""
import re

try:
    from .console_parity import PLAYER, main as compare
except ImportError:
    from console_parity import PLAYER, main as compare

NAME = 'server-refused-hits-parity'
AT = '8 -60 8'
# What has to come out on vanilla for the script to have tested anything.
SETUP = {'experience: enderman hit by a sword': True, 'experience: enderman that dodged an arrow': False,
         'experience: zombie hit by a sword': True, 'experience: zombie hit right after a stronger blow': False,
         'thrown: pig': True, 'thrown: pig that a stronger blow protects': False}


def shot(server):
    """The player's arrow flies at the enderman, which teleports away from it."""
    server.run('summon minecraft:arrow 8 -58.5 5 {NoGravity:1b}')
    server.run(f'data modify entity @e[type=minecraft:arrow,limit=1] Owner set from entity {PLAYER} UUID')
    server.run('data merge entity @e[type=minecraft:arrow,limit=1] {Motion:[0d,0d,1.5d]}')
    here = 'if entity @e[type=minecraft:enderman,x=8,y=-60,z=8,distance=..0.5]'
    server.until('the dodge', lambda: not server.passes(here), ticks=60)


def experience(server, mob, *hits):
    """Whether `mob` leaves experience when it dies after `hits`: `/damage` arguments, or what else to do."""
    server.run(f'summon minecraft:{mob} {AT} {{NoAI:1b,Tags:["hit"]}}')
    server.ticks(2)
    for hit in hits:
        hit(server) if callable(hit) else server.run(f'damage @e[tag=hit,limit=1] {hit}')
    server.ticks(2)
    server.run('kill @e[tag=hit]')
    server.ticks(30)
    found = server.passes('if entity @e[type=minecraft:experience_orb]')
    server.run('kill @e[type=!minecraft:player]')
    server.ticks(2)
    return found


def thrown(server):
    """Whether a zoglin throws a pig that cannot walk, for a plain pig and, 48 blocks away, for a protected one: a
    command block hurts that one more than the zoglin can, every tick, so that each blow falls into its immunity."""
    pigs = {'pig': (8, 'plain'), 'pig that a stronger blow protects': (-40, 'protected')}
    blocks = ['damage @e[tag=protected,limit=1] 30 minecraft:generic',
              'effect give @e[type=minecraft:pig] minecraft:instant_health 1 20 true',
              'execute as @e[type=minecraft:pig] at @s if block ~ ~-0.3 ~ minecraft:air run tag @s add thrown']
    for i, command in enumerate(blocks):
        server.run(f'setblock {i} -60 0 minecraft:repeating_command_block{{auto:1b,Command:\'{command}\'}}')
    # The zoglins come first, so that they also act first in each tick: the pig's own turn can end its immunity, and
    # the command block renews it before the zoglin's next turn.
    for x, _ in pigs.values():
        server.run(f'summon minecraft:zoglin {x} -60 10 {{PersistenceRequired:1b}}')
    for x, tag in pigs.values():
        server.run(f'summon minecraft:pig {x} -60 8 {{Tags:["{tag}"],PersistenceRequired:1b,Health:1000f,attributes:['
                   '{id:"minecraft:max_health",base:1000d},{id:"minecraft:movement_speed",base:0d}]}')
    server.ticks(200)
    found = {f'thrown: {name}': server.passes(f'if entity @e[tag={tag},tag=thrown]') for name, (_, tag) in pigs.items()}
    for i in range(len(blocks)):
        server.run(f'setblock {i} -60 0 minecraft:air')
    server.run('kill @e[type=!minecraft:player]')
    server.ticks(5)
    return found


def script(server):
    found = {}
    for command in ('difficulty normal', 'gamerule minecraft:command_block_output false', 'forceload add -48 0 15 15',
                    'time set midnight', f'gamemode creative {PLAYER}',
                    f'tp {PLAYER} 8.5 -60 14.5'):
        server.run(command)
    sword = f'2 minecraft:player_attack by {PLAYER}'
    found['experience: enderman hit by a sword'] = experience(server, 'enderman', sword)
    found['experience: enderman that dodged an arrow'] = experience(server, 'enderman', shot)
    found['experience: zombie hit by a sword'] = experience(server, 'zombie', sword)
    found['experience: zombie hit right after a stronger blow'] = experience(
        server, 'zombie', '5 minecraft:generic', sword)
    found.update(thrown(server))
    for command in (f'attribute {PLAYER} minecraft:max_health base set 1', f'gamemode survival {PLAYER}',
                    'summon minecraft:bee 8 -59 12'):
        server.run(command)
    server.ticks(10)
    start = len(server.server.lines)
    server.run(f'damage @e[type=minecraft:bee,limit=1] 1 minecraft:player_attack by {PLAYER}')

    def message():
        return next((m.group(0) for line in server.server.lines[start:]
                     if (m := re.search(rf'{PLAYER} (was|died|got).*', line))), None)
    server.until('the sting', message)
    found['killed by a bee'] = message().strip()
    return found


def main():
    compare(NAME, script, SETUP, 'Kill credit after hits that a mob took and refused, whom a zoglin throws, and the '
                                 'message of a death by a bee, on dedicated servers.')


if __name__ == '__main__':
    main()
