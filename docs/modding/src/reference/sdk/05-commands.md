# Commands

`cargo horizon-mod` fetches the [pinned SDK](03-in-a-project.md) itself and refuses a schema it doesn't know.
Run `new` from the parent folder and the project commands inside the mod. Direct native builds target the
client, without a launcher. For a [player's instance](../../how-to/native-mods/04-what-the-launcher-does.md)
or a [dedicated server](../../how-to/native-mods/12-standalone-server-export.md), the launcher builds
from source with its own toolchain.

| Command | What it does |
|---|---|
| `new <path> --template native\|wasm [--horizon <build>]` | Makes a code mod pinned to the current Nightly's build, or the one named, and fetches its SDK. Without `--template` it makes a content mod, which has no SDK. |
| `build` | Packs `target/horizon-mod/<id>.hmod` with [`uses.json`](04-fit.md#usesjson) when available. For native mods, then fetches the compiled SDK slices and builds a local dynamic library. |
| `build --wasm` | Compiles WebAssembly before packing the `.hmod`. |
| `run [--game <horizon-client>] [-- <game args>]` | For native mods, compiles the library without packing and starts a client in a scratch game folder with `native-mods.json`. It uses `--game` first, then a nonempty `HORIZON_CLIENT`, then the SDK client. Pass [prepared resources](../../start/first-mod.md#3-build-and-play) after `--`. For content mods, packs and runs the `.hmod`. |
| `check [--uses [--fetch-deprecations]]` | The package rules, then, for a code mod, fetches the pinned SDK when needed and runs `cargo check` for this computer and for wasm32 (adding that target to your Rust through rustup when it is missing; a mod that declares `[[internals]]`, `[[native.mixin]]`, `[[native.loop]]`, `[[native.bridge]]`, `[[native.state]]` or `[[native.module]]` is native-only, so wasm32 is skipped and `check` says so), then what the mod uses of its pinned build: `Greeter uses 14 items of the API (6 hooks, 5 methods, 3 types). Made for nightly-2026-11-13 (afe471c).` `--uses` lists each item with the line that brought it in, and how the mod builds each struct it builds with a literal. |
| `hooks <text> [--all]` | Searches the pinned build's hooks offline, by id, doc and their NeoForge, Fabric and Paper names; every word must match. `--all` searches every record. Matches in the id come first, then in a counterpart, then in the doc. |
| `sdk diff <build> <build>` | What changed in the surface from the first build to the second, [classified](02-surface.md#what-a-change-is), with [change notes](02-surface.md#change-notes) from the builds in between and the target under the changes they name. It reads only small files, so it works after compiled files are pruned. |
| `fits [<file.hmod>] [--build <build>]…` | Whether the mod, or a package, fits the current Nightly or each build named: one line per build, `made for`, `fits`, or `does not fit` with the changed items. |
| `update [--fetch-deprecations] [--horizon <build>]` | Prints what moving the pin to the current Nightly (or the build named) breaks in this mod, then moves it. |

Direct native builds support API mods, not mods that change the game through mixins. Use the launcher
for those builds.

Direct native `build` and `run` write compiler output to `target/horizon-mod/native/<commit>/build.log`
under the project (first 12 characters of the Horizon commit). For launcher builds, see
[Build log](../../how-to/native-mods/05-build-log.md).

## Reading migration notes

For both `sdk diff` and `update`, give [build names or commit shas](03-in-a-project.md#the-pin). For each
changed item the tool follows the verified `surface.previous` links from the target back to the starting build
and shows distinct guidance oldest first. For example, from A to C through B, you see B's notes before C's,
not A's. The comparison itself is still A against C: it doesn't report an item changed in B and restored in C.

If a link is missing, invalid, cyclic or unverifiable, the history runs the other way, or the walk would take
more than 128 comparisons or 16 MiB of expanded notes, the tool reports an **SDK migration history gap**. It still compares the two builds
but doesn't attribute notes from an unconnected chain to that move. A gap alone doesn't block an update.

### Deprecations that still fit

When `check --uses` can scan a code mod, it also checks the catalog at the pinned SDK commit.
`update` checks the **target** commit before moving the pin, even if none of the used signatures
changed. A warning identifies one matching item per deprecated group, its source location when
known, the deprecation date and the replacement. It reports static usage, not proof a path ran.
Wasm-only annotations are matched to direct source names with a single candidate call key in the scan.
If multiple owners of a same-named member survive the conservative scan anywhere in the source,
none of those call-only matches is reported. Generated imports, indirect wrappers and ambiguous
generic calls are not proof of use. The scan is not a Rust type checker; a missing warning does not
establish that a mod makes no deprecated calls. Guidance alone is not deprecation.

When a command first downloads the project's pinned SDK from the normal distribution, or when
`update` downloads its target SDK, the CLI also tries the official repository’s
`tools/ci/api-lifecycle.json` at that exact commit over HTTPS. It never substitutes `main`.
This is unsigned review metadata, not an SDK asset. It is cached separately under Horizon’s home
(`cargo-horizon-mod/lifecycle/`). Ordinary checks with a prepared SDK do not open a network
connection to fill this cache. For an older or incomplete cache, explicitly run
`cargo horizon-mod check --uses --fetch-deprecations` to fetch just the missing advisory.
Use `update --fetch-deprecations` to do the same for a warm **target** before repinning.
With `HORIZON_SDK_BASE` set or `CARGO_NET_OFFLINE=true`, even explicit requests are cache-only.
Cargo does not forward its global `--offline` argument to external subcommands; set
`CARGO_NET_OFFLINE=true` to disable advisory fetches even during an SDK download.
If the catalog cannot be read or matched, deprecation status is unknown. Neither an advisory
nor missing review metadata changes fit, exit status, the update decision, or the signed SDK.
A deprecation date is not a removal date.

## `fits`

`fits` exits 0 when every build fits, 1 when one does not, and 2 when it cannot tell: an input it cannot read or
fetch, or a question that doesn't apply (a content mod, a mod made for exactly one build, a package made by an older
tool). A mod's own scheduled CI can run it to learn of a break before players do:

```text
Greeter:
nightly-2026-11-13 (afe471c)  made for
nightly-2026-11-14 (0c1d2e3)  fits
nightly-2026-11-20 (9a8b7c6)  does not fit: 2 items changed
    the hook `player_logged_in` (changed)
    the method `ServerHost::give_item` (removed)
```

## `update`

Before it repins, `update` lists every item the mod uses that changed between the two builds, the source line that
uses it, for a removed item the closest one in the new build (one with the same counterpart name first, then the
nearest id and doc text), and the distinct `migrate` lines for the item, in order. A mod made for exactly one
build is only named; its internals declarations are checked as the pin moves.

The same checks without the tool, from a build's `surface.json` and a mod folder, are `horizon-stage uses` and
`horizon-stage fits` ([Checking a mod against a build](../../how-to/native-mods/14-checking-a-mod-against-a-build.md)).
