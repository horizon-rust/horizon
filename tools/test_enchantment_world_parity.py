#!/usr/bin/env python3
"""Compare data-pack block and particle enchantments with 26.4.1's entity effects."""
import json
import os

try:
    from . import interaction_lab as lib, lab
except ImportError:
    import interaction_lab as lib
    import lab


def corpus():
    log = "minecraft:oak_log|axis=y"
    stone = "minecraft:stone|"
    for old in [stone, log]:
        for provider in [
            {"id": "minecraft:oak_log", "properties": {"axis": "x"}},
            {"type": "simple", "state": "minecraft:gold_block"},
            {"type": "weighted", "entries": [
                {"data": "minecraft:stone", "weight": 1},
                {"data": "minecraft:iron_block", "weight": 2},
            ]},
        ]:
            for seed in [29, 103, 735]:
                for gate in [{}, {"predicate": {"type": "matching_blocks", "blocks": "stone"}}]:
                    yield {"seed": seed, "old": old, "effect": {
                        "type": "replace_block", "offset": [3, -1, 2],
                        "block_state": provider, "trigger_game_event": "block_place", **gate,
                    }}
    for state, properties in [
        (log, {"axis": "x", "missing": "x"}),
        (log, {"axis": "bad"}),
        (log, {"axis": "y"}),
        (stone, {"axis": "y"}),
        ("minecraft:oak_slab|type=top,waterlogged=false", {"type": "bottom", "waterlogged": "bad"}),
    ]:
        for extra in [{}, {"offset": [-2, 1, 0], "trigger_game_event": "minecraft:block_change"}]:
            yield {"seed": 17, "old": state, "effect": {
                "type": "set_block_properties", "properties": properties, **extra,
            }}
    positions = [
        {"type": "entity_position", "offset": 0.1},
        {"type": "in_bounding_box", "scale": 0.7, "offset": -0.25},
    ]
    uniform = {"type": "uniform", "min_inclusive": -0.75, "max_exclusive": 0.5}
    for horizontal in positions:
        for vertical in positions:
            for speed in [{}, {"speed": 1.0}, {"speed": uniform}]:
                for seed in [1, 173, 927355]:
                    yield {"seed": seed, "old": stone, "effect": {
                        "type": "spawn_particles", "particle": {"type": "flame"},
                        "horizontal_position": horizontal, "vertical_position": vertical,
                        "horizontal_velocity": {"movement_scale": -0.2, "base": uniform},
                        "vertical_velocity": {"base": 0.1}, **speed,
                    }}


def main():
    work = lib.work_dir("enchantment-world-parity")
    cases = list(corpus())
    inputs = work / "cases.jsonl"
    inputs.write_text("".join(json.dumps(case) + "\n" for case in cases), encoding="utf-8")
    oracle = lib.Vanilla(work)
    oracle.compile("ParityData", "VanillaBlockTransformerOracle", "VanillaEnchantmentWorldOracle")
    oracle.run("VanillaEnchantmentWorldOracle", inputs, work / "vanilla.txt")
    os.environ.setdefault("CARGO_TARGET_DIR", str(lab.LOCAL / "parity-target"))
    lib.cargo_example("horizon-client", "enchantment_world_probe", lib.RESOURCES, inputs, work / "rust.txt")
    differences = lib.compare(cases, work / "vanilla.txt", work / "rust.txt",
                              lambda case, _: case["effect"]["type"])
    raise SystemExit(1 if differences else 0)


if __name__ == "__main__":
    main()
