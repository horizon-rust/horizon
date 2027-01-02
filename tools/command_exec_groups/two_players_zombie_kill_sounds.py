"""`two players zombie kill sounds`: a villager that a zombie turns is still heard dying, whatever killed it (#33148)."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from _two_players import arena, leave_arena, mob_uuid, saved, summon, tick, uuid_tag  # noqa: E402

GROUP = 'two players zombie kill sounds'

ZOMBIE = 33148
KILLS = [f'/damage @e[type=villager,limit=1] 100 mob_attack by {mob_uuid(ZOMBIE)}',
         f'/summon tnt 8.5 210 8.5 {{fuse:1,owner:{uuid_tag(ZOMBIE)}}}',
         f'/summon small_fireball 9.5 210.9 8.5 {{Owner:{uuid_tag(ZOMBIE)},acceleration_power:0d,Motion:[-1.5d,0d,0d]}}',
         f'/summon arrow 9.5 210.9 8.5 {{Owner:{uuid_tag(ZOMBIE)},damage:9d,Motion:[-1.5d,0d,0d]}}']


def cases(cmd, setup):
    """`LivingEntity.hurtServer` plays the death sound before `die` lets the zombie turn the villager."""
    ops = [{'op': 'second_join'}]
    for villager, kill in enumerate(KILLS, ZOMBIE + 1):
        ops += arena(setup, villager, player='5.5 210 8.5') + setup('/difficulty hard') + [
            summon(cmd, 'villager', villager, '7.5 210 8.5', ',NoAI:1b,Health:1f'),
            summon(cmd, 'zombie', ZOMBIE, '12.5 210 12.5', ',NoAI:1b,Silent:1b'),
            tick(2), {'op': 'second_sounds', 'label': f'{villager} start', 'filter': '(none, only empties the queue)'},
            cmd(kill), tick(3), {'op': 'second_sounds', 'label': f'{villager} killed', 'filter': 'entity.villager'},
            cmd('/execute if entity @e[type=zombie_villager]'), saved(cmd, villager, 'Health')]
    return ops + setup('/difficulty normal') + leave_arena(setup)
