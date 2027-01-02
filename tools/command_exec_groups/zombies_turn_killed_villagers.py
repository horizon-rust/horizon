"""`zombies turn the villagers they kill`: with a shot, a blast or `/damage` too, not only with a bite (#33148)."""

GROUP = 'zombies turn the villagers they kill'

HAT = 'equipment:{head:{id:"stone_button",count:1}}'
SHOT = 'acceleration_power:0d,Motion:[-1.5d,0d,0d]'
HARM = ('potion_contents:{custom_effects:[{id:"instant_damage",amplifier:3,duration:1},'
        '{id:"levitation",duration:300}]}')
# Name, the killer, what it shoots and that entity's fields after its owner.
SHOTS = [('arrow', 'zombie', 'arrow', 'damage:9d,Motion:[-1.5d,0d,0d]'),
         ('trident', 'drowned', 'trident', 'Motion:[-1.5d,0d,0d]'),
         ('small fireball', 'husk', 'small_fireball', SHOT),
         ('fireball', 'zombie', 'fireball', SHOT),
         ('fireball blast', 'zombie', 'fireball', SHOT),
         ('wither skull', 'zombified_piglin', 'wither_skull', SHOT),
         ('primed TNT', 'zombie', 'tnt', 'fuse:3s'),
         ('punch arrow', 'zombie', 'arrow', 'damage:9d,Motion:[-1.5d,0d,0d],'
          'weapon:{id:"bow",count:1,components:{enchantments:{punch:5}}}'),
         ('burning arrow', 'zombie', 'arrow', 'damage:9d,Fire:200s,Motion:[-1.5d,0d,0d]'),
         ('shulker bullet', 'zombie', 'shulker_bullet', 'Steps:5,TXD:-1d,TYD:0d,TZD:0d,Motion:[-0.6d,0d,0d]'),
         ('splash potion', 'drowned', 'splash_potion',
          f'Motion:[-0.8d,0d,0d],Item:{{id:"splash_potion",count:1,components:{{{HARM}}}}}'),
         ('potion cloud', 'zombie', 'area_effect_cloud', f'Radius:4f,Duration:7,WaitTime:0,Age:3,{HARM}'),
         ('arrow of a skeleton', 'skeleton', 'arrow', 'damage:9d,Motion:[-1.5d,0d,0d]')]
KILLERS = ('zombie', 'husk', 'drowned', 'zombie_villager', 'zombified_piglin', 'skeleton')
TYPES = ('mob_attack', 'thorns', 'indirect_magic')


def cases(cmd, setup):
    """`LivingEntity.die` asks `sourceEntity.killedEntity`, whatever the damage was, and before the hit
    pushes its victim. `Zombie.killedEntity` turns a villager on hard, never on easy, and then nothing drops."""
    x0, y, z0 = 9728, 250, 9216
    near = f'x={x0 - 8},y={y - 8},z={z0 - 8},dx=80,dy=40,dz=80'
    # A fireball's blast leaves fire at random spots, which burns the items of a later lane.
    clear = (f'/fill {x0} {y} {z0} {x0 + 60} {y + 5} {z0 + 63} air replace fire',
             f'/kill @e[type=!player,{near}]', f'/kill @e[type=!player,{near}]')
    ops = [cmd(f'/forceload add {x0 - 8} {z0 - 8} {x0 + 71} {z0 + 71}', False),
           {'op': 'wait_chunks', 'chunks': [[(x0 >> 4) + dx, (z0 >> 4) + dz] for dx in range(5) for dz in range(5)]},
           *setup('/tick unfreeze', '/gamerule mob_drops true', '/gamerule entity_drops true', '/gamemode creative @s',
                  f'/tp @s {x0 + 30} {y + 20} {z0 + 30}', f'/fill {x0} {y - 1} {z0} {x0 + 60} {y - 1} {z0 + 63} bedrock',
                  # In the sun a zombie villager catches fire at a random moment.
                  '/time set 18000',
                  '/scoreboard objectives add turned_kills minecraft.custom:minecraft.mob_kills')]

    def villager(n, x, z, fields='Health:1f'):
        return (f'/summon villager {x}.5 {y} {z}.5 {{UUID:[I;78,0,0,{n}],NoAI:1b,{fields},Tags:["turned_{n}"],'
                'VillagerData:{profession:"farmer",level:3,type:"plains"},Xp:77,'
                'equipment:{mainhand:{id:"bread",count:1}},drop_chances:{mainhand:2f}}')

    def look(n, x, z, *also):
        area = f'x={x - 3},y={y - 1},z={z - 3},dx=9,dy=4,dz=6'
        tag = f'@e[type=zombie_villager,tag=turned_{n},limit=1]'
        return [cmd(f'/execute if entity @e[type=villager,tag=turned_{n}]'), cmd(f'/execute if entity {tag}'),
                cmd(f'/execute if entity @e[type=item,{area}]'), cmd(f'/execute if entity @e[type=experience_orb,{area}]'),
                *(cmd(f'/data get entity {tag} {path}') for path in ('VillagerData', 'Xp', 'equipment.mainhand.id', 'Motion', *also))]

    for difficulty in ('hard', 'easy'):
        ops += setup(*clear, f'/difficulty {difficulty}')
        lanes = []
        for n, (name, kind, shot, fields) in enumerate(SHOTS, 1):
            x, z = x0 + 8 + 30 * (n % 2), z0 - 4 + 5 * n
            owner = '{}:[I;77,0,0,{}]'.format('owner' if shot == 'tnt' else 'Owner', n)
            ops += setup(villager(n, x, z, 'Health:10f' if 'blast' in name else 'Health:1f'),
                         f'/summon {kind} {x + 9}.5 {y} {z}.5 {{UUID:[I;77,0,0,{n}],NoAI:1b,Silent:1b,{HAT}}}',
                         f'/summon {shot} {x + 2}.5 {y}.{0 if shot == "tnt" else 9} {z}.5 {{{owner},{fields}}}')
            lanes.append((n, x, z, *(() if shot == 'fireball' else ('Fire', 'active_effects'))))
        ops.append({'op': 'tick', 'n': 8})
        for lane in lanes:
            ops += look(*lane)
    ops += setup(*clear, '/difficulty hard')
    for n, kind in enumerate(KILLERS, 20):
        x, z = x0 + 8, z0 + 2 + 7 * (n - 19)
        ops += setup(villager(n, x, z), f'/summon {kind} {x + 9}.5 {y} {z}.5 {{UUID:[I;77,0,0,{n}],NoAI:1b,{HAT}}}')
        ops.append(cmd(f'/damage @e[tag=turned_{n},limit=1] 100 {TYPES[n % 3]} by 0000004d-0000-0000-0000-0000000000{n:02x}'))
        ops.append(cmd(f'/execute if entity @e[type=zombie_villager,tag=turned_{n}]'))
        ops.append({'op': 'tick', 'n': 2})
        ops += look(n, x, z)
    # The player who hurt it gets the kill. A zombie that hurt it first does not turn it.
    # A wither keeps the credit of a kill without aggro, and a turned villager leaves no rose.
    hits = {30: ('1 player_attack by @s', '100 mob_attack by {0}'), 31: ('1 mob_attack by {0}', '100 fall'),
            32: ('100 mob_attack',),
            33: ('1 mob_attack by 0000004f-0000-0000-0000-000000000000', '100 mob_attack_no_aggro by {0}')}
    ops += setup(*clear, '/scoreboard players set @s turned_kills 0',
                 f'/summon wither {x0 + 50}.5 {y} {z0 + 30}.5 {{UUID:[I;79,0,0,0],NoAI:1b,Silent:1b}}')
    for n, blows in hits.items():
        x, z = x0 + 8, z0 + 2 + 7 * (n - 29)
        ops += setup(villager(n, x, z, 'Health:20f'), f'/summon zombie {x + 9}.5 {y} {z}.5 {{UUID:[I;77,0,0,{n}],NoAI:1b,{HAT}}}')
        for blow in blows:
            ops += setup(f'/damage @e[tag=turned_{n},limit=1] '
                         + blow.format(f'0000004d-0000-0000-0000-0000000000{n:02x}'))
            ops.append({'op': 'tick', 'n': 12})
        ops += [*look(n, x, z), cmd('/scoreboard players get @s turned_kills')]
    return ops + setup(*clear, '/time set 1000', '/difficulty normal', '/gamerule mob_drops false', '/gamerule entity_drops false',
                       '/scoreboard objectives remove turned_kills',
                       f'/fill {x0} {y - 1} {z0} {x0 + 60} {y - 1} {z0 + 63} air',
                       f'/forceload remove {x0 - 8} {z0 - 8} {x0 + 71} {z0 + 71}', '/tp @s 8.5 230 8.5 0 0') + [
        {'op': 'settle'}, {'op': 'tick', 'n': 2}]
