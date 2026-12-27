# bullet-inject

Turns a set of mods into something the game actually loads. It builds the overlay, starts the injector and
makes sure nothing is left behind if something goes wrong.

## Where it sits in the flow

```text
mods chosen ──▶ compatibility check ──▶ overlay build ──▶ injector armed ──▶ game starts ──▶ overlay served
                (drop broken mods)      (native, cached)   (in champ select)                 (DLL in game)
```

1. **Compatibility check.** Every custom mod is checked against the current game. A mod whose data files
   point to files that no longer exist after a patch would crash the loading screen. Such a mod is dropped,
   and the user is warned. Files that cannot be read or parsed are reported in `ModCompat.unreadable`, so the
   mod no longer counts as checked. The app logs them and keeps the mod; only links that are proven missing
   drop it.
2. **Overlay build.** The builder indexes the installed game's archives. The index is cached and refreshed
   when a file's size or modification time changes. For every archive a mod touches, the builder writes a copy
   that holds the mod's files and the original bytes of everything else. Entries that turn out identical to the
   game's are dropped, so the overlay stays small.
3. **Injector armed.** The on-disk provider plans the patch during champion select and writes it into the game
   files before the game process exists (`provider/on_disk`). No external injector runs.
4. **Game starts.** The game reads the patched files; after it exits the originals are put back.

The LTK patcher providers (the LTF bridge driving the Mod Manager, and the standalone `ltk_patcher_host.exe` with
`ltk_patcher_dll.dll`, its discovery and the DLL end-of-life check) are compiled only with the opt-in `ltk` Cargo
feature. Release builds leave it off: those providers are never probed, selected or started, and nothing LTK-related
is shown in the interface. `cargo xtask check` still runs clippy with `--features ltk` so the code keeps compiling.

## What is inside

| File | Purpose |
| --- | --- |
| `build/mod_compat/mod.rs` | Finds broken references inside a mod before it is used, and relinks a shared skin file the patch renamed to its single successor in the installed game |
| `build/mod_compat/assets.rs` | Reads asset formats from their headers and finds the game's new name for a renamed asset path |
| `build/mod_compat/repair.rs` | `Repairer`: rewrites a mod's bins and assets against the installed game, for packed WADs and folders |
| `build/old_sounds/` | Sound banks of a mod made for an older game: its own sounds under the header of the installed game's bank |
| `build/old_textures/mod.rs` | Finds textures a mod still ships under the `.dds` name the game has since moved to `.tex`, converts them and moves them to the current name |
| `build/old_textures/names.rs` | Reads the current texture names from the bins of one game WAD, starting from the bins with a known path and in offset order |
| `build/mod_compat/files/` | The one walker of a mod's WADs, packed or as folders, nested or in `RAW`; the check and the builder both use it |
| `build/mod_compat/pass/` | Reads each bin of a mod once, relinks it, renames its stale assets and reports what resolves nowhere |
| `build/overlay_builder/groups/` | Tells which selected mods are independent: they change different game archives and share no path. A mod whose archive the game does not have is never treated as independent |
| `build/overlay_builder/mod.rs` | Builds the overlay from the installed game and the selected mods; a custom mod's bins get every field of an older type converted to the type the game now declares before they are merged, also when the mod's archive has a name of its own |
| `build/overlay_builder/game_index.rs` | Index of the game's WADs, kept in memory and on disk until a WAD changes; an index built while some WADs were unreadable is used for that run and never kept. The saved index is keyed by paths relative to the game folder, so another spelling of that folder keeps it. Also reads a champion's own WAD once, in file order, ahead of the patcher build |
| `build/overlay_builder/mods.rs` | Index of a mod's WADs and loose files, stale bins retyped against the game, entries identical to the game dropped |
| `build/overlay_builder/index/` | Reads the selected mods. A mod or a WAD of it that cannot be used is left out with its cause, and the others still apply |
| `build/overlay_builder/language/` | Moves the voice files of a mod made for another language to the installed one, when that language has the same file |
| `build/overlay_builder/merge/mod.rs` | Adds a mod's entries to every game archive that holds them. A full overlay starts each archive from the game's own table of contents; an on-disk plan only lists the mod's entries, so no other game archive is opened. It also lists the mod's BINs equal to the game's, with the game's checksum: they name files the mod changes and are written only when one of those files moves. The loop stops between game archives when the build is cancelled |
| `build/overlay_builder/map_materials/` | A mod that replaces a map's geometry gets the materials that geometry names added to the map's materials file, taken object by object from the game's own files of the same map. When a material exists nowhere, or the completed file does not fit, the geometry stays out with one warning and the match keeps the game's map |
| `build/overlay_builder/report.rs` | Logs each overlay WAD and writes the overlay manifest |
| `build/overlay_builder/store.rs` | The stored base WADs moved in and out of the overlay, and removal of stray WADs left by an earlier build (counted when they cannot be removed or listed) |
| `build/overlay_cache/mod.rs` | Reuses a previous overlay when the same mods were chosen and the game has not changed; recording fails on a game WAD that exists but cannot be read |
| `build/overlay.rs` | Overlay configuration and locations |
| `build/wadalign/borrow/donors/` | The game files that lend their slots to mod files with no slot of their own. Tier 0 is a fixed list plus the client fonts of other languages. The `.scb` meshes of the list lend only to meshes, so no other file is read through a mesh path, and an old `.sco` mesh is converted to `.scb` on its way to a donor. Tier 1 (`loot.rs`) is read from the installed game: the images the loot lists in `Global.wad.client` name, inside three folders, minus the ones other BINs name. A list missing after a patch only makes the tier smaller; a BIN that excludes images missing or unreadable closes the tier, with one warning. No loot donor is used in Teamfight Tactics or by a mod that touches its files. Sound banks lend through `borrow/banks/`: unused champion skin banks first, then the banks of map features the server switches on, then the ward skin bank; Classic Rift lends `MODE_Jade_SFX`, which its own map loads, only after every other bank |
| `build/wadalign/borrow/assign/` | Which file goes to which slot. Files with the same content share one slot. A file fits when it is no larger than the slot and its compressed frame leaves room for the checksum, so each file is compressed once per level and every slot is tested by arithmetic. The match is a maximum bipartite matching by augmenting paths, in the order BIN, mesh, animation, texture, rest: an accepted file is never lost to a later one. Tier 0 is filled before tier 1 is opened |
| `build/wadalign/borrow/rewrite/` | Points the mod's BINs at the borrowed slots. `pass/demand.rs` decides who may borrow: a file no BIN of the mod names takes no donor; it counts as lost when the game's own archive has it and as unreferenced when nothing does. Files named only by BINs the game never loads take donors last. BINs reserve their slots before the other files, BINs that link each other are hosted from the last one linked to the first, and a redirect stays only when a chain of placed BINs leads to it |
| `build/wadalign/carriers/` | Mod files that no BIN of the mod names and that cannot be written in place (chunked, sharing their bytes with another file, or too large). `wanted.rs` finds them in champion and map archives; nothing else opens an archive. `closure.rs` follows the BINs the game loads: for a champion `skin0.bin`, the skins the mod's paths point to, their links and the units their texts mention; for a map the shipping BIN and the materials of every variant. The other skins are read only for files still unnamed. Each BIN that names a wanted file joins the plan with the game's bytes, so `borrow/rewrite` gives the file a donor and rewrites the BIN; one that ends unchanged is never written. A BIN needs a writable slot in its archive and in every map archive that also holds it, and one that ends in no slot is taken out with its files and the plan is made again. `spread.rs`: a file that more than five archives hold is not written in place; it gets a donor through those BINs, or stays out with its reason in the log. The champion's root BIN (`<c>/<c>.bin`) is read and never rewritten: files only it names keep the game's version |
| `build/wadalign/write/staging/` | The prepared copies of the game's archives that hold a match's patch (`_bullet_sources` on the game's volume). `index.json` records every range a patch was written to, and is saved durably before the first byte is written; a recorded range is forgotten only after it was rewritten from the game file and flushed, which happens at the next start with League closed. One lock serializes the arm, the reset and the background copies. Slots are written as whole 4 KiB pages (`runs.rs`): the bytes around a slot come from the page frames the plan carries, or from the game file when a run's frames do not cover its pages, so a write never reads the copy first. `stage_missing` copies the archives a plan touches ahead of the write (while the arm plans, or from a pick warm-up) and stops between blocks when asked, leaving no partial copy; it never repairs or recopies a copy that is current |
| `build/wadalign/kept/` | Planned patches kept on disk (`state\wad_plans_v1`), one file per key. `key.rs`: the key covers the planner revision, the game folder, every game archive's path, size and modification time, the map rules and each mod file's path, size and content hash. `codec.rs`: the file format, read with every length checked against the bytes left, archive paths confined to the game folder, slots in rising order and a content hash at the end. `mod.rs`: the store, capped at 1 GiB with the least recently used plans removed first; a file that fails a check is removed and the patch is planned again. Room is made by removing plans of another Bullet version and then the oldest ones until the cap and 2 GiB of free space both hold; if removing all of them would not be enough, none is removed. The plan of an unselected mod is dated as ten years old, so it leaves first, and storing one never removes a selected plan |
| `injector/overlay_process/mod.rs` | Lifecycle of the native host: waits for its signals, notices when it exits and kills it if Bullet drops it; a `Hooked` signal that arrives while waiting for `Armed` satisfies the wait |
| `injector/overlay_process/native.rs` | Starts `bullet-br.exe`, passes the StarGate file path, and turns its stdout and stderr into signals and structured failures |
| `pipeline/mod.rs` | Orchestrates build → arm → confirm |
| `pipeline/overlay.rs` | Builds the overlay for a pipeline run and records it in the overlay cache, unless stray WADs from an earlier build could not be removed |
| `provider/ltk/mod.rs` | LTK patcher providers, built only with the `ltk` feature: LTF bridge and standalone host probes, standalone pair discovery, binary validation and spawn |
| `provider/ltk_off.rs` | Same interface without the `ltk` feature: those providers report that they are not in this build and never start |
| `provider/on_disk/mod.rs` | The on-disk provider: restores a patch left by an earlier match, plans the patch from the game and the mods, writes it before the game starts and undoes it after the game exits |
| `provider/on_disk/plan.rs` | Where an arm's plan comes from: read from the kept plan when the game's own files are in place and the key matches, planned otherwise. A warm-up keeps its plan at once; an arm keeps it in the background however the arm ended, unless the write step proved the plan itself wrong. A plan built while a game archive could not be read is used once and never kept |
| `provider/on_disk/compose/` | Puts a patch together from one kept plan for each independent mod, so adding a map or a font to a ready skin plans nothing again. Only the missing part is planned, away from the slots the others already use. Mods that change the same game archive, or that write the same slot, are planned together as before |
| `provider/on_disk/warm.rs` | Pick warm-up: plans the on-disk patch for a pick before its arm without restoring anything or touching the game's files, keeps the plan for the arm, then copies the archives the plan touches that have no prepared copy. One plan runs at a time (the real plan waits for a warm-up step in progress); a patch of Bullet still on the game files skips it, and nothing is copied while a game process exists or an arm runs. `warm_spare`, for a mod that is installed but not selected, only plans: it copies nothing and keeps the plan ranked below every selected one until an arm reads it |
| `provider/on_disk/compose/` | Puts a patch together from one kept plan for each independent mod, so adding a map or a font to a ready skin plans nothing again. Only the missing part is planned, away from the slots the others already use. Mods that change the same game archive, or that write the same slot, are planned together as before. `late.rs` plans the skin name of the loading screen on its own thread: recompressing the game text took 9 to 18 s on one user's PC, so an arm waits for it at most 3 s after the skins are ready and applies them without it. A warm-up waits for as long as it takes, and one that is cut short leaves the work to the arm |
| `provider/on_disk/warm.rs` | Pick warm-up: plans the on-disk patch for a pick before its arm without restoring anything or touching the game's files, keeps the plan for the arm, then copies the archives the plan touches that have no prepared copy. One plan runs at a time (the real plan waits for a warm-up step in progress); a patch of Bullet still on the game files skips it, and nothing is copied while a game process exists or an arm runs. `warm_spare`, for a mod that is installed but not selected, only plans: it copies nothing and keeps the plan ranked below every selected one until an arm reads it |
| `provider/on_disk/restore/uninstall.rs` | The `bullet.exe --uninstall-cleanup` action: puts the game's original files back, then deletes `_bullet_sources` only when the folder carries Bullet's file index, never following links. Exit codes: 0 clean, 2 game open, 3 originals not restored (record and copies stay), 4 originals back but a copies folder stayed |
| `injector/trust/mod.rs` | Runs Bullet's own engine (`bullet-br.exe`, `bullet-br.dll`) only when it carries the publisher the build pins in `BULLET_NATIVE_PUBLISHER` |
| `injector/dll_validator.rs` | SHA-256 helpers used to tell installed and published DLLs apart |

## Rules the builder follows

- **Keep the game's bytes and header.** Unchanged entries are copied exactly as the game shipped them, and every
  rebuilt archive keeps the game's header (signature and checksum). The game checks its archives, and a copy
  recompressed or written with another header is rejected as corrupt.
- **A path that several archives hold changes in all of them.** Some paths exist both in a champion archive and
  in a map archive (Zed's shadow is in `Map11.wad.client` too). Changing only one side makes the game report the
  archive as inconsistent, and leaving the path out leaves that part of the skin on its default look, so the
  map archive is rebuilt as well.
- **A game archive is copied once, then reused.** When a mod only replaces entries the archive already has, the
  rebuilt archive is the game file copied byte for byte with the new entries appended and its table updated.
  The copy is kept until the game file changes (outside the served folder when a build does not need it), and
  the map archives a champion shares are copied as soon as the champion is locked in. A 2.5 GB map is copied
  once per patch; switching skins afterwards takes milliseconds.
- **A cached overlay is reused only for the same inputs and the same builder.** Its fingerprint records every
  mod file, base game archive and output archive, plus the builder and its revision; an unknown builder or
  another revision rebuilds it.
- **A cache is never recorded over doubt.** A stray overlay WAD that cannot be removed, or a game WAD that
  exists but cannot be read, leaves the overlay without a fingerprint so the next match rebuilds it; an index
  of the game's WADs that skipped unreadable files is not saved.
- **The engine is verified first.** In a build that pins `BULLET_NATIVE_PUBLISHER`, a native engine file signed
  by anyone else, unsigned or with a broken signature is refused. If a file is missing, the user is told to
  reinstall Bullet. There is no other injector to fall back to.

## Technical Interoperability & Boundaries

Bullet's native engine is used strictly for overlay archive redirection.
Arbitrary memory tampering, anti-cheat tampering, and process identity spoofing are strictly prohibited.

## No suspension

Bullet never suspends the game or opens its threads. The anti-cheat refuses it even from an elevated process
with the debug privilege, so the fallback never worked in a match, and the calls it needed are the ones
antivirus heuristics weigh most. The late path, when the game starts before the injector is armed, builds the
overlay and arms the injector within a fixed time budget instead.

## Testing

```powershell
cargo test -p bullet-inject
```

`tests/native_overlay_faithful.rs` builds an overlay from a real game install and checks, entry by entry, that
unchanged data is byte-identical to the game's and that each archive keeps the game's header
(`BULLET_FAITHFUL_MODS`, `BULLET_FAITHFUL_MOD` and `BULLET_FAITHFUL_SECOND` choose the mods). Anything that affects what happens inside the game still has
to be confirmed in a real match.
