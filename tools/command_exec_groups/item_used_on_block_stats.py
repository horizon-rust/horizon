"""`item used on block stats`: which uses of cushions, brushes and water bottles on a block count as "Times Used"."""

GROUP = 'item used on block stats'

COLORS = ('white orange magenta light_blue yellow lime pink gray light_gray cyan purple blue brown green red '
          'black').split()
WATER_BOTTLE = 'potion[potion_contents="water"]'


def cases(cmd, setup):
    """`ItemStack.useOn` counts the item after each success, but not after a FAIL or in adventure mode. A water
    bottle poured into a water cauldron reads the item after it is used up, so the last one counts as air."""
    x, y, z = 8, 222, 8
    clear = f'/fill 4 {y} 4 12 {y + 3} 12 air'
    ops = setup('/clear @s', clear, f'/fill 4 {y - 1} 4 12 {y - 1} 12 stone', f'/tp @s {x}.5 {y} {z - 1}.5 0 35',
                '/scoreboard objectives add air_used minecraft.used:minecraft.air')

    def uses(item, used, air=0, mode='survival', block='stone', face=1, times=1):
        name = item.partition('[')[0]
        count = 2 if 'max_stack_size' in item else 1
        out = setup('/kill @e[type=cushion]', clear,
                    f'/gamemode {mode} @s', f'/setblock {x} {y} {z + 1} {block}',
                    f'/item replace entity @s weapon.mainhand with {item} {count}',
                    f'/scoreboard objectives add item_used minecraft.used:minecraft.{name}',
                    '/scoreboard players set @s item_used 0', '/scoreboard players set @s air_used 0')
        for _ in range(times):
            out += [{'op': 'use_block', 'pos': [x, y, z + 1], 'face': face}, {'op': 'tick', 'n': 1}]
        return out + [cmd('/scoreboard players get @s item_used', expect_result=used),
                      cmd('/scoreboard players get @s air_used', expect_result=air),
                      *setup('/clear @s', '/scoreboard objectives remove item_used'), {'op': 'tick', 'n': 1}]

    for color in COLORS:
        ops += uses(f'{color}_cushion', 1)
    stacked = 'white_cushion[max_stack_size=16]'
    # The side of a block and a place that already has a cushion refuse it.
    ops += uses(stacked, 0, face=2) + uses(stacked, 1, times=2)
    ops += uses('white_cushion', 1, mode='creative') + uses('white_cushion', 0, mode='adventure')
    ops += uses('brush', 1) + uses('brush', 1, block='suspicious_sand') + uses('brush', 0, mode='adventure')
    ops += uses('brush', 1, mode='creative')
    ops += uses('brush[can_place_on={blocks:"stone"}]', 1, mode='adventure')
    two = 'potion[potion_contents="water",max_stack_size=2]'
    for level in (1, 2):
        block = f'water_cauldron[level={level}]'
        ops += uses(WATER_BOTTLE, 0, air=1, block=block) + uses(WATER_BOTTLE, 1, block=block, mode='creative')
        ops += uses(two, 1, block=block)
    ops += uses(WATER_BOTTLE, 0, block='water_cauldron[level=3]') + uses(WATER_BOTTLE, 1, block='cauldron')
    return ops + setup('/scoreboard objectives remove air_used', '/gamemode creative @s', '/kill @e[type=cushion]',
                       f'/fill 4 {y - 1} 4 12 {y + 3} 12 air', '/clear @s')
