# Mod-first design review

Start with the mod you would write today. If that works, ship it. If several mods would use the same
algorithm, share a Rust library. If they need to talk to each other, try a
[mod-defined capability](../modding/src/concepts/capabilities/own-capability.md). If a mod still
cannot do the job, propose the smallest reusable change that would let it.

Keep vanilla behavior, world authority, validation, efficient data access and rendering primitives in
Horizon. Keep domain rules, algorithms and presentation with the mods that choose them. An official
mod can ship with the game. Existing published contracts keep their [SDK guarantees](mod-api/direction.md#what-is-published-stays).

| Goal | Possible Horizon responsibility | Mod or shared library |
| --- | --- | --- |
| Connect rotating machines | Query neighbors in bulk and exchange capabilities | Gears, RPM, stress and network simulation |
| Recognize a multiblock | Read block states and tags consistently | Match patterns and find hollow shells |
| Browse recipes | Query recipes, draw slots and validate transfers on the server | Search, layout, paging and shortcuts |
| Show a minimap or PvP HUD | Cached terrain, textures, confirmed hits and HUD placement | Map presentation, combo and click counters |
| Run a distant farm | Load chunks and enforce global spawn limits | Decide where and when to simulate a player |
| Move a structure | Snapshot blocks and apply moves safely | Compute mass and inertia |

## What belongs in the API

The mod API is Horizon's version of Fabric API and NeoForge: general tools that any mod can build on.
A new part should meet all three:

1. **It is about the game, not about a mod.** It exposes something Minecraft has or does. Describing it
   needs no words from a mod, such as "RPM", "crusher" or "recipe viewer".
2. **A mod can't already do it** with the rest of the API, a mixin or an ordinary Rust library. A Wasm limit can
   justify a general tool, but not a finished feature.
3. **Unrelated mods could use it.** One real mod is enough to start when the missing primitive is clear.

A matching Fabric API, NeoForge or Paper feature is good evidence. Copy its name and behavior where possible.
Shared standards that let different mods work together, such as energy, can also belong in the API.

| Request | In the API? | Instead |
| --- | --- | --- |
| Tell me when a block changes | Yes | |
| Let me draw a custom model in the world | Yes | |
| Add belts and gears | No | The mod codes them and shares its network through a capability |
| Add a minimap | No | A HUD layer, map data and drawing |
| Swap the chestplate with this slot | No | Inventory clicks |
| Let only official mods change this setting | No | The same API every mod uses |

## Existing API to look into

These published parts might not have been added under the rule above. The list approves no removal and sets no
date. They stay supported under the [SDK guarantees](mod-api/direction.md#what-is-published-stays) unless a
separate decision retires one of them. Horizon doesn't have to maintain a replacement library.

| Part | Where it could live |
| --- | --- |
| Kinetic networks: `Kinetic*`, `KINETIC`, `kinetic_*_at`, `advance_angle` | A mod or rotation library |
| Machine recipe files: `data/<id>/horizon/machine/` | The mod's own recipe type |
| Multiblock matching: `Pattern*`, `Cuboid*`, `Legend`, `CellMatcher` | A Rust library |
| Carrier mass: `carrier_mass`, `Carrier*` | A mod or physics library |
| Recipe panel: `panel_*`, `PanelStyle`, `PanelEvent`, `RecipeView`, `RecipeWell` | The Recipes mod, once [ported](https://github.com/horizon-rust/horizon-mods/issues/1214) |
| Minimap: `minimap`, `minimap_markers` | The Minimap mod, once [ported](https://github.com/horizon-rust/horizon-mods/issues/1214) |
| Passages: `register_passage`, `cross_passage`, `Passage*` | A portal mod |
| Extra equipment slots: `mod_slot_changed`, `mod_slot_will_change` | A shared slot library |
| `zoom`, `fullbright`, `set_fullbright` | A mod |
| `swap_chest_armor`, `player_anti_xray_active`, `set_experience_bar_pinned` | General inventory, terrain view and HUD calls |
| `exchange_region`, `region_occupied` | A mod, using world access |
| Far terrain: `client_far_surface`, `client_lod_columns` | A map mod |
| `official_extra_settings` | Settings open to every mod |

Recording and playback (`replay_*`, `recording_*`, `recordings`, `start_export`) are a separate question from
the Replay Studio editor, which is already a mod. They need their own decision and are not on this list.

To propose retiring a part, open one PR for that part and show:

- which published mods use it, including mods whose source is not in `horizon-mods`;
- what happens to versions players already have installed, especially Wasm packages the loader could refuse;
- how those mods move to the replacement, as the [lifecycle rules](mod-api/lifecycle.md#moving-a-feature-to-a-mod) require.

## Before implementation

Use the [design form](https://github.com/horizon-rust/horizon/issues/new?template=design.yml) for new public mod
API, hooks, host or wire contracts, platform crates, non-vanilla gameplay systems and built-in features that
could be mods. Bundling a mod with Horizon also needs review, even when it uses only the existing SDK.
Explain why it should ship with the game, who enables it and what happens to existing settings and saves
if it is disabled. This applies at any size, even if the addition fixes a port. Ordinary fixes, vanilla parity,
internal optimizations, code moves, tests and docs that introduce none of these follow the normal process.

For an existing issue, use the same seven `###` headings. A short answer to each is enough.

1. **Limitation** — give an example a mod author or player can reproduce.
2. **Existing API** — identify the nearest alternatives and the gap.
3. **Mod or library** — explain what a native mod, shared library or custom capability can own.
4. **Smallest primitive** — spell out the proposed interface and what stays outside Horizon.
5. **Other uses** — give independent examples if available. A concrete gap can justify a first user.
6. **Compatibility** — identify the obligations for existing mods, wire formats, settings and saves.
7. **Performance** — when performance is the reason, compare representative workloads with a mod or batched
   implementation. Include native and Wasm costs where relevant. Otherwise say performance is not the reason.

## Approval

1. Open a `Design:` or `mod API:` issue. Keep it open until the PR merges. The bot shows the missing answers
   or a command with the current revision. A council member or an active listed trusted reviewer reads the
   proposal and posts the exact `/design approve <revision>` command alone in a new comment. The reviewer
   must be independent of the issue author and the person taking the work. Wait for approval before `/claim`.
2. Include `Design: #123` on its own line in the PR description. Keep `Fixes #123` too when closing the issue.
   Record new public IDs and Wasm calls in the [lifecycle catalog](mod-api/lifecycle.md).
   Large changes can use the same issue for [the spec](../../CONTRIBUTING.md#large-pull-requests).
3. A reviewer compares the actual diff to the approved scope and uses the **PR's** approval command on the PR.
   For SDK changes, check the [published mod comparison](../nightly-mod-check.md#before-merge) for
   affected packages, their dependents and gaps in coverage.
   The same independent reviewer can do both checks. A push requires a new scope check. A changed proposal
   needs approval on the issue again. After an issue decision, comment `/design check` on the PR to refresh
   its note. After approval, re-run failed jobs on the current head. No empty commit is necessary.
4. For a missed case or a change of plan, reviewers use `/design hold`. Use `/design mod` to redirect a feature.
   To reconsider a smaller proposal, update it and have a reviewer post `/design hold` to get the new
   approval command. Use a fresh comment for every decision. Leave earlier commands intact.
   An edited decision command puts the design on hold until a reviewer posts a fresh decision.
   Agents must leave these decisions to people.

### Reading the labels

| Label | Next step |
| --- | --- |
| `needs-design` | Read the bot note. Fill in missing answers, link the proposal or get an independent decision. |
| `design-approved` | The current issue or PR revision has a design decision. Continue normal review and CI. |
| `belongs-in-mod` | Move the feature to a mod or library. A reviewer can reopen a narrower proposal with `/design hold`. |
| `architecture-review` | Greptile was requested separately. Its advice cannot grant or block approval. |

**Already open PRs** stay open. The rollout leaves existing claims and checks alone. The next edit,
push or `/design check` refreshes the note. The merge queue checks the current design even if the PR
passed CI before rollout. For an affected PR, reuse its existing issue, add the seven answers and get
both decisions before queueing. If a queue check failed, queue the PR again after approval.

**Reviewers** should check whether an existing hook or a shared library already suffices and compare the
diff with the approved primitive. Use `/design hold` for a missed case, including a gameplay rule inside
an existing function. After a proposal edit, ask the contributor to refresh the PR with `/design check`.

The bot maintains one note and one decision label.
Approval comes from the current revision and the reviewer's numeric GitHub ID. A label, a PR checkbox,
a bot review or a copied command from another revision cannot grant approval. A paused trusted-reviewer
list leaves only council members eligible. Normal code review, proof requirements and CODEOWNERS still apply.

## What automation catches

The required `verify` check compares exported SDK IDs and host calls. In the merge queue it compares each
squash with its parent, so only the PR that adds a contract needs approval for it. The bot and queue also inspect
new declarations, wire handlers, platform entries in the layer map, built-in modules and game PRs marked
`feature` or `extra`. They read GitHub data using the base branch's policy. The queue checks each PR head
against live decisions again, including ordinary team merges. If an SDK addition surfaces only in CI, add
the design link to get the review note. A reviewer still needs to read the diff for gameplay policy hidden
inside an existing function.

A **new bundled provider** triggers review regardless of the PR title, kind or labels. The gate checks
for a new `extras/mods/<name>/horizon-mod.toml`, a new mod ID or enabling `builtin` in an existing
manifest. It also checks for new built-in registrations in `horizon-official` and `horizon-mod-host`,
so wiring up a previously added package gets its own scope check. A version bump, a fix inside an
existing mod or moving an unchanged registration within its crate does not trigger this rule.
If GitHub omits a patch needed to check a manifest or registration, the gate requests review.

### Optional second opinion

[Greptile](https://www.greptile.com/docs/code-review/greptile-config-reference) reviews PRs to main
with the `architecture-review` label. Its instructions ask for one concrete recommendation and a smaller
alternative where possible. Auto-approval and the status check are off. Its availability never decides a merge.

Set the repository variable `GREPTILE_ARCHITECTURE` to `budgeted` for Plus reviews on ready PRs with
approved proposals. The workflow requests at most 620 labelled reviews in 31 days. It reserves the last
40 for capabilities and wire contracts. Below 120 requests in the past week, it also reviews other
approved designs alongside mod API declarations and engine extension points. To narrow the scope, use
`mod-api` or `capabilities`. Clear the variable to stop automatic labelling.

The workflow counts open and closed PRs with the label by last update, so later activity can keep a
review in the count longer. Leave the label on across pushes. The budget estimates requests, not actual
billing. At three credits each, 620 reviews leave 140 of Horizon's 2,000 monthly OSS credits for manual
reviews and repeats when a labelled PR reopens or becomes ready again. Keep paid overflow disabled in
Greptile. A maintainer can add the label directly for a difficult case.
