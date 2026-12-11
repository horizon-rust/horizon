"""tools/state_dump.py's diff: alignment, first-difference naming and the volatile list
(docs/shared-state-dump.md), on hand-written dumps with known differences."""
import copy
import json
import tempfile
import unittest
from pathlib import Path

from tools import state_dump


def entity(uuid='00000000-0000-0000-0000-000000000001', kind='minecraft:pig', pos=None):
    return {'uuid': uuid, 'type': kind, 'id': 7, 'pos': pos or [0.5, -59.0, 0.5],
            'motion': [0.0, 0.0, 0.0], 'rotation': [90.0, 0.0], 'health': 10.0,
            'random': {'state': 12345, 'cached_gaussian_bits': None}}


def tick(number, entities=None):
    return {'version': 1, 'tick': number, 'dimension': 'minecraft:overworld',
            'level_random': {'state': 999, 'cached_gaussian_bits': None}, 'rand_value': 42,
            'counters': {'next_entity': 8}, 'entities': entities or [entity()],
            'block_entities': [{'type': 'minecraft:chest', 'pos': [0, -60, 4],
                                'data': {'$c': {'Items': {'$list': []}}}}],
            'scheduled_ticks': {'block': [{'trigger_tick': number + 2, 'type': 'minecraft:sand',
                                           'pos': [6, -58, 4], 'priority': 0, 'sub_tick_order': 3}],
                                'fluid': []}}


def diffs(a_rows, b_rows, strict=False):
    a = {('minecraft:overworld', r['tick']): r for r in a_rows}
    b = {('minecraft:overworld', r['tick']): r for r in b_rows}
    return state_dump.diff_dumps(a, b, ['minecraft:overworld'], strict)


class StateDumpDiffTest(unittest.TestCase):
    def test_identical_dumps_diff_clean(self):
        rows = [tick(0), tick(1)]
        self.assertEqual(diffs(rows, copy.deepcopy(rows)), [])

    def test_first_difference_names_tick_and_field(self):
        a = [tick(0), tick(1)]
        b = copy.deepcopy(a)
        b[1]['entities'][0]['pos'] = [0.5, -58.0, 0.5]
        found = diffs(a, b)
        self.assertEqual(len(found), 1)
        dim, tick_no, path, x, y = found[0]
        self.assertEqual((dim, tick_no), ('minecraft:overworld', 1))
        self.assertEqual(state_dump.path_text(path), 'entities[minecraft:pig/00000000-0000-0000-0000-000000000001].pos[1]')
        self.assertEqual((x, y), (-59.0, -58.0))

    def test_volatile_fields_ignored_unless_strict(self):
        a = [tick(0)]
        b = copy.deepcopy(a)
        b[0]['rand_value'] = -1
        b[0]['counters']['next_entity'] = 9000
        b[0]['entities'][0]['id'] = 123456
        self.assertEqual(diffs(a, b), [])
        strict_paths = {state_dump.path_text(p) for _, _, p, _, _ in diffs(a, b, strict=True)}
        self.assertIn('rand_value', strict_paths)
        self.assertIn('counters.next_entity', strict_paths)
        self.assertTrue(any(p.endswith('.id') for p in strict_paths))

    def test_last_frozen_line_wins(self):
        frozen = tick(0)
        later = copy.deepcopy(frozen)
        later['entities'][0]['pos'] = [9.5, -59.0, 0.5]
        a = state_dump.load_dump(self.write([frozen, later]))
        b = state_dump.load_dump(self.write([later]))
        self.assertEqual(diffs(list(a.values()), list(b.values())), [])

    def test_missing_entity_and_block_entity_data(self):
        a = [tick(0)]
        b = copy.deepcopy(a)
        b[0]['entities'] = []
        b[0]['block_entities'][0]['data'] = {'$c': {'Items': {'$list': [{'$c': {}}]}}}
        found = diffs(a, b)
        paths = {state_dump.path_text(p) for _, _, p, _, _ in found}
        self.assertTrue(any(p.startswith('entities[minecraft:pig/') for p in paths))
        self.assertIn('block_entities[minecraft:chest[0, -60, 4]].data.$c.Items.$list.#len', paths)

    def test_bases_align_offset_dumps(self):
        a = [tick(5), tick(6)]
        b = [tick(0), tick(1)]
        for side in (a, b):
            for row in side:
                row['scheduled_ticks']['block'][0]['trigger_tick'] = row['tick'] + 2
        loaded_a = state_dump.load_dump(self.write(a), 5)
        loaded_b = state_dump.load_dump(self.write(b), 0)
        self.assertEqual(state_dump.diff_dumps(loaded_a, loaded_b, ['minecraft:overworld'], False), [])
        # without the bases the same dumps are five ticks apart
        unbased = state_dump.diff_dumps(
            {('minecraft:overworld', r['tick']): r for r in a},
            {('minecraft:overworld', r['tick']): r for r in b}, ['minecraft:overworld'], False)
        self.assertTrue(unbased)

    def write(self, rows):
        folder = tempfile.mkdtemp()
        path = Path(folder) / 'dump.jsonl'
        path.write_text(''.join(json.dumps(r) + '\n' for r in rows))
        return path


if __name__ == '__main__':
    unittest.main()
