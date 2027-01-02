#!/usr/bin/env python3
"""What goes into a jukebox by itself, on a dedicated server, against vanilla's.

Hoppers and droppers over a jukebox hold a disc, a stick with the `jukebox_playable` component and a disc without it
(`JukeboxBlockEntity.canPlaceItem`). A sculk sensor hears a disc that a hopper puts in, and none that the jukebox takes
from the chest above it (`notifyItemChangedInJukebox`).
"""
try:
    from .console_parity import PLAYER, main as compare
except ImportError:
    from console_parity import PLAYER, main as compare

NAME = 'server-jukebox-parity'
ITEMS = {'disc': 'minecraft:music_disc_cat', 'playable stick': 'minecraft:stick[minecraft:jukebox_playable="minecraft:cat"]',
         'disc that is not playable': 'minecraft:music_disc_cat[!minecraft:jukebox_playable]'}
SETUP = {'hopper loads a disc': True, 'hopper loads a playable stick': True,
         'hopper loads a disc that is not playable': False, 'dropper loads a disc': True,
         'dropper loads a playable stick': True, 'dropper loads a disc that is not playable': False,
         'hopper: the disc goes in': True, 'hopper: the disc plays': True,
         'hopper: a sculk sensor hears it go in': True, 'chest: the disc goes in': True, 'chest: the disc plays': True,
         'chest: a sculk sensor hears it go in': False}


def script(server):
    found = {}
    server.run(f'gamemode spectator {PLAYER}', f'tp {PLAYER} 8 -50 8', 'forceload add 0 0 15 31')
    server.ticks(5)
    for z, source in ((2, 'hopper'), (6, 'dropper')):
        for i, item in enumerate(ITEMS.values()):
            x = 2 + 4 * i
            server.run(f'setblock {x} -60 {z} minecraft:jukebox', f'setblock {x} -59 {z} minecraft:{source}[facing=down]',
                       f'item replace block {x} -59 {z} container.0 with {item}')
            if source == 'dropper':
                server.run(f'setblock {x} -58 {z} minecraft:redstone_block')
    server.ticks(40)
    for z, source in ((2, 'hopper'), (6, 'dropper')):
        for i, name in enumerate(ITEMS):
            x = 2 + 4 * i
            found[f'{source} loads a {name}'] = server.passes(f'if block {x} -60 {z} minecraft:jukebox[has_record=true]')
    # `/item` itself makes no vibration, so a sensor wakes only from the disc that then goes into the jukebox.
    for z, source in ((16, 'hopper[facing=down]'), (28, 'chest')):
        server.run(f'setblock 2 -60 {z} minecraft:jukebox', f'setblock 2 -59 {z} minecraft:{source}',
                   f'setblock 2 -60 {z + 1} minecraft:redstone_wire')
        server.ticks(5)
        server.run(f'setblock 5 -60 {z} minecraft:sculk_sensor')
        server.ticks(10)
        server.run(f'item replace block 2 -59 {z} container.0 with {ITEMS["disc"]}')
        woke, quiet = False, f'if block 5 -60 {z} minecraft:sculk_sensor[sculk_sensor_phase=inactive]'
        for _ in range(20):
            woke |= not server.passes(quiet)
            server.ticks(2)
        name = source.split('[')[0]
        found[f'{name}: the disc goes in'] = server.passes(f'if block 2 -60 {z} minecraft:jukebox[has_record=true]')
        # A jukebox gives a signal only while a song plays (`JukeboxBlock.getSignal`).
        found[f'{name}: the disc plays'] = server.passes(f'if block 2 -60 {z + 1} minecraft:redstone_wire[power=15]')
        found[f'{name}: a sculk sensor hears it go in'] = woke
    return found


def main():
    compare(NAME, script, SETUP, 'The items hoppers and droppers put into a jukebox, and the discs a sculk sensor hears going in, '
                                 'on dedicated servers.')


if __name__ == '__main__':
    main()
