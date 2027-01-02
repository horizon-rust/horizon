#!/usr/bin/env python3
"""What dispensed shears and a wind burst do to the entities at a block, on a dedicated server, against vanilla's.

- a dispenser's shears cut every lead of the boat or the fence knot in front of it (`Entity.shearOffAllLeashConnections`),
  and shear a sheep;
- a wind charge that bursts on a hive turns the bees around it on a player nearby (`BeehiveBlock.onExplosionHit`).
"""
try:
    from .console_parity import PLAYER, main as compare
except ImportError:
    from console_parity import PLAYER, main as compare

NAME = 'server-block-effects-parity'
SETUP = {'boat on a fence knot: leashed': True, 'boat on a fence knot: still leashed': False,
         'pig on the knot: leashed': True, 'pig on the knot: still leashed': False, 'sheep: sheared': True,
         'bee by the hive: angry before': False, 'bee by the hive: angry': True}


def script(server):
    found = {}
    server.run('difficulty normal', f'gamemode survival {PLAYER}', f'effect give {PLAYER} minecraft:resistance infinite 4 true',
               f'tp {PLAYER} 10.5 -60 26.5', 'forceload add 0 0 31 31')
    server.ticks(5)
    # A dispenser each for a boat, a fence with a knot that holds a pig two blocks away, and a sheep.
    for x, block in ((4, 'air'), (12, 'oak_fence'), (20, 'air')):
        server.run(f'setblock {x} -60 4 minecraft:dispenser[facing=south]', f'setblock {x} -60 5 minecraft:{block}',
                   f'item replace block {x} -60 4 container.0 with minecraft:shears')
    server.run('setblock 4 -60 9 minecraft:oak_fence', 'summon minecraft:sheep 20.5 -60 5.5 {NoAI:1b}',
               'summon minecraft:oak_boat 4.5 -60 5.5 {Tags:["boat"],leash:[I;4,-60,9]}',
               'summon minecraft:pig 12.5 -60 7.5 {NoAI:1b,Tags:["pig"],leash:[I;12,-60,5]}')
    server.ticks(20)
    leads = {'boat on a fence knot': 'boat', 'pig on the knot': 'pig'}
    for name, tag in leads.items():
        found[f'{name}: leashed'] = server.passes(f'if data entity @e[tag={tag},limit=1] leash')
    for x in (4, 12, 20):
        server.run(f'setblock {x} -60 3 minecraft:redstone_block')
    server.ticks(20)
    for name, tag in leads.items():
        found[f'{name}: still leashed'] = server.passes(f'if data entity @e[tag={tag},limit=1] leash')
    found['sheep: sheared'] = server.passes('if entity @e[type=minecraft:sheep,nbt={Sheared:1b}]')
    for x in (4, 12, 20):
        found[f'damage of the shears at {x}'] = server.passes(
            f'if items block {x} -60 4 container.0 minecraft:shears[minecraft:damage=1]')
    server.run('setblock 10 -60 20 minecraft:bee_nest', 'summon minecraft:bee 13 -59 20')
    server.ticks(10)
    angry = 'if data entity @e[type=minecraft:bee,limit=1] angry_at'
    found['bee by the hive: angry before'] = server.passes(angry)
    server.run('summon minecraft:wind_charge 10.5 -57.5 20.5 {Motion:[0d,-1d,0d]}')
    server.ticks(20)
    found['bee by the hive: angry'] = server.passes(angry)
    return found


def main():
    compare(NAME, script, SETUP, 'What dispensed shears do to leads and a sheep, and a wind burst to the bees at a '
                                 'hive, on dedicated servers.')


if __name__ == '__main__':
    main()
