# wadalign

Fits the entries of a mod into slots that already exist in the game's WADs. A slot keeps its compressed size,
uncompressed size and XXH3, so no table of contents changes. A file the game has no fitting slot for borrows the
slot of a file the match does not load.

In: entries from the overlay builder and the game folder. Out: a `WadAlignPatch` (bytes per WAD and offset), the
prepared copies that carry it, and the list of files that did not fit.

## Modules

| Module | What it does |
| --- | --- |
| `mod.rs` | `build_patch`, cache prewarm, the active map |
| `host_index` | Table of the slots of the game's WADs, cached on disk by file stamp |
| `plan` | Puts each entry into its own slot, converting a texture format when needed |
| `carriers` | Finds the game BINs that name a mod file no mod BIN names, and repoints them |
| `borrow` | Picks donor slots (static, loot images, fonts, banks) and rewrites BIN paths to them |
| `skin0` | Hosts a `skin0.bin` that does not fit, linked from its own slot |
| `content` | Classifies entries and reports what reached no slot |
| `kept` | Saves a finished plan and reuses it for the same mods and game |
| `patch` | `WadAlignPatch`, `SlotPatch`, slot keys |
| `write` | Prepared copies, recovery state and restore |
| `stats` | Counters and timings of one planning run |

## Rules

- A chunk is a zstd frame plus a skippable frame whose end is solved so the slot checksum still matches.
- A slot shared by several paths is written only when all of them get the same payload.
- Files with the same content share one donor. A slot goes to one file only.
- A file that no BIN can name takes no donor. BINs reserve their slots before the files they name.
- A BIN that does not change is never written. A champion root BIN is read, never rewritten.
- A donor must be a file the match does not load. If the list that proves it cannot be read, that donor tier
  closes. TFT and mods that touch the loot files get no loot donor.
- The `.scb` meshes of the fixed donor list lend only to meshes, so no other file is read through a mesh path. An old
  `.sco` mesh is converted to `.scb` on its way to a donor.
- Sound banks lend through `borrow/banks/`: unused champion skin banks first, then the banks of map features the
  server switches on, then the ward skin bank. Classic Rift lends `MODE_Jade_SFX`, which its own map loads, only after
  every other bank.
- Every patched range is recorded and flushed before the first byte is written, so an interrupted run is repaired
  from the game file.
- Prepared copies live in `_bullet_sources` on the game's volume, outside the game folder. One lock serialises
  arm, reset and background copies.
- A kept plan's key covers the planner revision, every game archive (path, size, time), the map rules and every mod
  file (path, size, content hash). Raise the revision when planning changes, or old plans are reused.

At run time the patch goes into the prepared copies, which [`ltf`](../../provider/README.md#the-stub-in-srcltf) receives. The in-place
`apply` has no caller outside tests. `restore_from_disk` puts back patches an earlier run left in game files.

## How it fails

| Log line | Meaning |
| --- | --- |
| `Mod entries that reach no slot; the game keeps its own asset for each, ...` | Named files, texture or sound looks base |
| `No mod entries placed in game WAD host slots` | Empty patch |
| `The main skin BIN is left out; the skin shows the base look and the other files of the mod stay` | No slot for it |
| `Sound banks loaded together share a Wwise bank ID; ...` | Some sounds will be missing |
| `Not enough free space to prepare the game files; skins that need them are refused until there is` | Free disk space |
| `The prepared file index is unreadable; it is rebuilt from scratch` | Copies are made again |
| `A kept plan could not be used; it is removed and the patch is planned again` | Slower arm, same result |
| `Slot already holds a Bullet patch; its original bytes are gone from the file` | Repair the game files |
| `wadalign recovery pack is missing while patched WAD slots remain on disk; Riot Client repair is required` | Repair the game |

`WadAlign patch computed` summarises each plan: `placed`, `own`, `borrowed`, `dropped`, `content`. With
`BULLET_LOG=debug`, `Mod entry outcomes` lists each entry as `in` or `OUT`. Failures of one kind are logged once
per run and counted after that.

Kept plans are in `state\wad_plans_v1`, up to 1 GiB, least recently used removed first. Room is made by removing plans
of another Bullet version and then the oldest ones until the cap and 2 GiB of free space both hold. If removing all of
them would not be enough, none of the current version is removed. The plan of an unselected mod is dated as ten years
old, so it leaves first, and storing one never removes a selected plan.

## Tests

```powershell
cargo test -p bullet-inject wadalign
```

Tests sit beside each module (`plan_tests`, `borrow/place_tests`, `carriers/tests`, `write/staging/tests.rs`).
Two tests of `borrow/pool_tests` are ignored because they need an installed game. `cargo xtask wadalign-probe` and
`cargo xtask wadalign-audit` run the planner against a real install, see `xtask/README.md`.

## Read next

[`overlay_builder`](../overlay_builder/README.md), [`provider`](../../provider/README.md),
[crate README](../../../README.md), `bullet-wad` alignment and texture code.
