# Structs a mod builds and structs a mod receives

Contract for [arismoko/horizon#2862](https://github.com/arismoko/horizon/issues/2862). Every public struct in `horizon-mod-api`
and its vocabulary crate that forms the mod-authoring surface is exactly one of two kinds.

1. **A type a mod builds** (definitions, options, screens, declarations): `#[non_exhaustive]` with public fields and
   `Default` or a constructor. Build it from `Default::default()` or the constructor and set the public fields you
   need, so a field added later never breaks the mod:

   ```rust,ignore
   let mut screen = Screen::new(176.0, 166.0);
   screen.slots = slots;
   ```

   Where a field has no neutral value (an identity, such as a registry id), the type has a constructor that takes
   the required fields and leaves the rest at their defaults, and no `Default` that would invent one.
2. **A type a mod only receives** (event payloads, snapshots, contexts such as `HurtSource`, `Victim` or `Hit`):
   `#[non_exhaustive]`. A mod reads its fields but can't build it or match it without `..`. The game builds it
   through its crate's private built mirror and `From`.

Both kinds are `#[non_exhaustive]`, so a mod cannot build either with a struct literal outside its crate.

## The check

`tools/mod_api_struct_kinds.py` reads the sources and lists the structs that are neither: a mod can build them
with a literal (named fields, all `pub`, not `#[non_exhaustive]`), but they have no `Default` and no constructor.
`python tools/mod_api_struct_kinds.py --summary` prints the counts.

`tests/test_mod_api_struct_kinds.py` checks a downward-only ceiling, not equality. Parallel
classification batches need not edit the ceiling; a decrease is accepted without a shared-line change.
The ceiling is a regression budget, not proof that every newly added struct has a kind.

This source scanner cannot expand `macro_rules!` or build scripts, can count fixed-name declarations
inside unused macro templates, and does not follow `pub use` reachability. Mirrors are excluded only
at the crate's private built-mirror paths. Engine socket records are also excluded only when they carry both
`#[doc(hidden)]` and the explicit `// hidden: platform-owned instrumentation plumbing, not a mod authoring surface.`
marker, inside the closed engine socket file set in the tool. Neither a hidden attribute alone,
that marker alone, nor both annotations outside those socket files exclude a mod-facing struct.

The batches go by module. Kind 2 is applied mechanically; which fields of a kind 1 type are required is decided by
hand. Each batch updates the samples and this book in the same PR, with no aliases or shims.
