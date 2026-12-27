# overlay_builder

Merges a list of mods with the installed game. It ends in one of two ways: `build` writes overlay WADs to a folder,
and `plan` keeps the merged entries in memory for the on-disk patch.

In: game folder, mods folder, mod names in order, a cancel flag. Out: overlay WADs plus a manifest, or entries per
game WAD.

## Modules

| Module | What it does |
| --- | --- |
| `mod.rs` | `plan` and `build`, the order of the passes, `OVERLAY_BUILDER_REVISION` |
| `game_index` | Indexes every WAD under `DATA/FINAL`; kept on disk by fingerprint |
| `groups` | Splits mods into groups that share no archive and no path |
| `index` | Reads one mod (`META/info.json` is required) and reports what it leaves out |
| `language` | Moves voice files made for another language to the installed one |
| `map_materials` | Adds the map materials that a mod's map geometry needs, from the game's own files |
| `merge` | Adds one mod's entries to the overlay, per mount |
| `mods` | Converts old `.bin` field types, resolves conflicts, drops entries equal to the game's |
| `report` | Summary of each overlay WAD and the manifest |
| `store` | Keeps and restores copies of game WADs, removes stray overlay WADs |

Order for each mod: index, drop `SubChunkTOC` entries, language, old textures, old sounds, unplaced mounts,
conflicts. Then, for all mods: stale bins, map materials, merge.

## Rules

- An entry that does not change keeps the game's compressed bytes, and a rewritten WAD keeps the game's header. A
  map WAD with another header was rejected by the game as corrupt.
- A path held by several archives changes in all of them (Zed's shadow is also in `Map11.wad.client`). Changing
  one side only ends in an "Inconsistent" crash, and leaving it out keeps the default look for that part.
- When two mods replace the same entry, the later one in the list wins.
- A game index with unreadable WADs is not saved, or the gap would outlive its cause.
- A game WAD copy is reused until the game file changes: copying a map takes tens of seconds.
- Cancel is checked between mods and returns `InjectError::Cancelled`.

## How it fails

`plan` fails on a folder with no WAD under `DATA/FINAL` (`not a valid game folder`). The build fails when nothing
is left to merge and something failed. A mod part that cannot be used is left out and logged:

| Log line | Meaning |
| --- | --- |
| `Game WADs left out of the overlay index (unreadable or not v3.4); an index with unreadable WADs is not kept` | Game files could not be read |
| `Parts of the mod were left out; everything else is armed` | Named parts of one mod are missing |
| `Mods with nothing that differs from the game were skipped; they change nothing this match` | The mod is a no-op on this patch |
| `Mods replace the same entries; the mod later in the list wins` | Order decided the result |
| `The mod's map geometry was left out; the match keeps the game's own map` | Its materials could not be completed |
| `Mod bins could not be checked against the game's property types; they are merged as they are` | No type conversion |
| `Kept game WAD copy not restored; it is copied again` | Slower build, same result |
| `Stray overlay WADs could not be removed or listed; the game may load them this match` | Clean the overlay folder |

Success logs `Native overlay built`, or `Mod entries planned in memory; no overlay WAD is written for an on-disk
patch` from the on-disk provider.

## Tests

`cargo test -p bullet-inject overlay_builder`. `mods_tests/old_mods.rs` is ignored: it needs `BULLET_GAME_DIR` and
`BULLET_OLD_MODS_DIR` (use a copy, because it repairs the mods it reads).

## Read next

[`build`](../README.md), [`wadalign`](../wadalign/README.md), [`provider`](../../provider/README.md).
