# build

Turns staged mods into what the game will read: either a patch of the game's own archive slots or a folder of
overlay WADs. Nothing here starts a process or touches the running game.

In: mod folders (`META/info.json` plus `WAD/`) and the installed game. Out: a `WadAlignPatch` or an overlay folder,
with every file that could not be carried named in the log.

## Modules

| Module | What it does |
| --- | --- |
| `gamedata` | Compiles a mod's `GameData` layers (in `META/info.json`) into PROP bins for the installed game |
| `loading_cards` | Resizes a mod's loading picture to the size of the game's own (private) |
| `mod_compat` | Checks a mod against the installed patch; relinks renamed bins and assets |
| `old_sounds` | Gives an outdated sound bank the header of the game's own bank (private) |
| `old_textures` | Turns `.dds` files the game now asks for as `.tex` into `.tex` with the current name (private) |
| `overlay` | `OverlayConfig` and the creation of the overlay folder |
| [`overlay_builder`](overlay_builder/README.md) | Indexes the game, merges the mods, writes overlay WADs or plans entries in memory |
| `overlay_cache` | Says whether an overlay folder on disk still matches its mods and the game |
| [`wadalign`](wadalign/README.md) | Fits the planned entries into existing slots of the game's WADs, writes and restores them |

`loading_cards`, `old_sounds` and `old_textures` run inside `overlay_builder`, on every plan.

## Rules

- What a current format looks like is read from the installed game, never from a list per patch or per skin. A list
  would be wrong after the next patch.
- A file that cannot be converted stays as the game's own, and the log says which and why.
- Only what is shown to break is converted. An old file the game still reads is left as it came.
- A mod is dropped before the build only when it links a `.bin` that exists nowhere, because that crashes the
  loading screen. Unreadable entries keep the mod.

## How it fails

| Log line | Meaning |
| --- | --- |
| `Custom mod is incompatible with the installed patch (...)` | Dropped by the app after `mod_compat` |
| `Could not compile GameData mod locally; keeping original manifest` | The mod is planned without its `GameData` layers |
| `A bin of the mod could not be read, so its old textures cannot be told from the ones it uses; they are left as they are` | No texture of that mod is converted |
| `Old textures of the mod are in a format that cannot be converted; the game's own textures stay` | Named count and first error |
| `Game sound banks could not be read; old sounds of the mod may stay silent` | Banks stay as they came |
| `A loading picture of the mod has another size and cannot be converted; it may look cut` | Kept as it came; the game draws by pixel, so another size repeats or cuts it |
| `Overlay cache checked` with `fresh=false` | The `reason` field says why the folder is rebuilt |
| `Overlay cache fingerprint could not be removed; a stale overlay may be reused` | Delete `.overlay_fingerprint.json` in the overlay folder |

`overlay_cache` compares the builder revision, the mod list, each mod file (size and time), each game WAD and each
overlay WAD (size and header checksum), and looks for stray WADs. Raise `OVERLAY_BUILDER_REVISION` when the output
of the builder changes, or old folders are reused.

## Tests

`cargo test -p bullet-inject mod_compat`, and likewise `gamedata`, `old_textures`, `old_sounds`, `overlay_cache`.
Each module keeps its tests beside it. `old_textures/real_tests.rs` is ignored by default: it reads an installed
game.

## Read next

[Crate README](../../README.md), [`pipeline`](../pipeline/README.md), [`provider`](../provider/README.md), and
`bullet-wad` for the formats.
