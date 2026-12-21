# AppleSkin

AppleSkin 26.3 for Fabric, ported to Horizon as a built-in client mod
(`extras/mods/appleskin`, crate `horizon-appleskin`): the food, saturation and estimated-health
overlays on the HUD, the food values in an item's tooltip, the exhaustion bar behind the hunger
row, a line in the F3 overlay, and the saturation/exhaustion sync the client half needs. Off
until a player turns it on, like every other built-in mod: **Options → Mods → AppleSkin**, with
its settings on the same page.

The original is Unlicense; the port ships its icon sheet unchanged
(`assets/appleskin/textures/gui/icons.png`) and is itself Unlicense-compatible under the
repository's licence. `horizon-mod.toml` records it in `ported_from`.

## What it shows

| Overlay | Where | AppleSkin's code |
|---|---|---|
| Saturation arcs on the hunger row, brighter the more a shank holds | `gui_layer_post` of `minecraft:player_health` | `HUDOverlayHandler.drawSaturationOverlay` |
| The hunger the held food restores, flashing, `_hunger` icons for rotten food | same | `drawHungerOverlay` |
| The saturation the held food adds, flashing | same | `drawSaturationOverlay` |
| The health food's natural regeneration would bring back, as faint containers and hearts | same | `drawHealthOverlay`, `shouldShowEstimatedHealth` |
| Exhaustion as a progress bar behind the hunger icons (4.0 is the maximum) | `gui_layer_pre` of the same layer | `onPreRenderFood`, `drawExhaustionOverlay` |
| Hunger and saturation in a food's tooltip | `tooltip_component`/`tooltip_component_draw` | `TooltipOverlayHandler` |
| `hunger: 20, sat: 5, exh: 0.00/4` in F3 | a debug entry, `appleskin:food_stats` | `DebugInfoHudEntry` |

The numbers are AppleSkin's, not approximations: the same icon jitter (vanilla's
`Random` seeded with `tick * 312871` as a wrapping `int`, which `extras/mods/appleskin/src/hud.rs`
reproduces), the same flash cycle (±0.125 a client tick between -0.5 and 1.5, clamped and scaled by
`max_hud_overlay_flash_alpha`), the same dark-green/brown/red outlines in tooltips, and the same
estimated health simulation, which spends saturation six points at a time and stops when the
hunger bar falls under 18.

Both the vanilla rows and these overlays draw: AppleSkin's overlays are translucent and sit on
top of vanilla's hearts and hunger icons, so the port answers `health_hud` with nothing (Horizon
keeps drawing the rows) and takes the row inputs it is handed. See
`extras/mods/appleskin/src/hud.rs` for why that hook, and `docs/modding/src/how-to/client/
hud-drawing.md` for the layers.

## Settings

AppleSkin's nine options, under the same names and with the same defaults (`config/appleskin.json5`
there, Horizon's settings store here, with the labels and tooltips its `en_us.json` ships):

`show_food_values_in_tooltip`, `show_food_values_in_tooltip_always`, `show_saturation_hud_overlay`,
`show_food_values_hud_overlay`, `show_food_values_hud_overlay_when_offhand`,
`show_food_exhaustion_hud_underlay`, `show_food_health_hud_overlay`,
`show_vanilla_animations_overlay`, and the `max_hud_overlay_flash_alpha` slider (0 to 1 in steps of
0.05, default 0.65).

## The sync

Vanilla syncs a player's saturation with their health and never the exhaustion that eats it, so
AppleSkin's server half sends both to its client half, on three channels
(`appleskin:saturation`, `appleskin:exhaustion`, `appleskin:natural_regeneration`), every tick
where they changed (exhaustion only when it moves by 0.01 or more) and whenever the
`natural_regeneration` game rule changes. The port declares the same three as typed,
**optional** payloads: a peer that does not speak them (a vanilla server, or Horizon without the
mod) is still joinable, and the overlays fall back to what the client knows itself.

Two differences, both forced by the platform:

* AppleSkin writes the received values into the client player's `FoodData`. A mod cannot write
  another object's food data here, so the port keeps them beside the HUD state and reads them in
  place of the client's copies. The overlays show the same numbers; a *mod* that reads the
  player's food data itself still sees the client's unsaturated copies.
* A `side = "client"` mod runs in the game the player is playing, so in single player and on a
  LAN host both halves run, as AppleSkin's do in the same JVM. On a dedicated server without
  the mod the client half shows the saturation vanilla syncs and no exhaustion bar, because the
  client's own exhaustion is zero there: vanilla never sends it, which is why AppleSkin ships a
  server half at all.

The HUD, the tooltip and the F3 line read the player's food data with the host's
`player_food`, the whole record (`food level`, `saturation`, `exhaustion`). The players area
answered hunger with booleans only, so the port added that host read
(`crates/horizon-mod-vocab/changes/players-host-food.toml`); it forwards to the game's existing
read, so it changes no behaviour for anyone else.

## Divergences

* The F3 line joins vanilla's `Memory` group; AppleSkin opens a section of its own
  (`appleskin:debug_info`), which Horizon's debug entries cannot do — they pick a vanilla group.
* `shouldShowEstimatedHealth` skips the estimate on peaceful, where the player heals without
  food. Vanilla's client learns the difficulty from `ClientboundChangeDifficultyPacket`, and the
  mod API has no client-side read of it (the level's own read is a server one), so this gate
  stays open: in peaceful the estimate can show where AppleSkin would hide it. Every other gate
  — the option, the section's own hide, health below the maximum, hunger under 18, poison,
  wither and regeneration — is AppleSkin's.
* The hunger row is shown whenever the player has no mount health row, vanilla's rule. Horizon's
  `hud_status_layout` hook can ask for it to stay visible while riding; the overlay does not
  follow that yet (nothing sets it by default).
* Not ported: the REI/JEI plugins, the ModMenu/cloth-config screen, the `FoodValuesEvent` plugin
  API (a Horizon mod would need a hook of its own to change food values) and the Fabric
  entrypoints.

## Tests

* `cargo test -p horizon-appleskin` — the food model, the random, the offsets, the flash, the
  tooltip layout and the debug line, each against vectors taken from AppleSkin's sources.
* `tools/test_appleskin_parity.py` — the same cases through `AppleSkinOracle` (AppleSkin's
  arithmetic, copied out of its Java) and through the port's functions
  (`extras/mods/appleskin/tests/parity.rs`), compared bit for bit.
