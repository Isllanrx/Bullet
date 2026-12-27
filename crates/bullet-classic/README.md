# bullet-classic

Generates skin mods directly from the game you have installed. No pre-built skin package is needed: the skin
is extracted from the game's own archives for the current patch, so it always matches the game version.

## Where it sits in the flow

When you pick a skin, Bullet needs a mod that makes the champion load that skin in place of the default one.
This crate produces that mod. It then goes to `bullet-inject`, which applies it to the game.

| Case | Entry point | Result |
| --- | --- | --- |
| Store skins and chromas | `generator::StandardChampion` | The chosen `SkinN` moved into the default slot, with its companions |
| Classic Rift | `generator::ClassicChampion` | The chosen skin written into the classic default slots |
| Loading screen name | `loading_name::build_loading_name_mod` | A string table that shows the chosen skin's name |
| TFT cosmetics | `tft::build_tft_mod` | Tactician, boom, portal and arena swaps |

## Source layout

| Segment | What is in it |
| --- | --- |
| [`src/generation`](src/generation/README.md) | How a skin is generated, step by step, plus Classic Rift, loading names and TFT |
| [`src/animation`](src/animation/README.md) | Form change (`Ctrl+5`), ability variants, effects and special looks |
| [`src/audio`](src/audio/README.md) | Sound banks and per-form sound switches |
| [`src/mesh`](src/mesh/README.md) | Skeletons, skinned meshes and the merge of forms into one model |
| `src/binary.rs` | Bounds-checked little-endian reads shared by the mesh and sound bank parsers |
| `src/error.rs` | `ClassicError` |

All modules are re-exported flat by `lib.rs` (for example `bullet_classic::form_graph`).

## Design notes

- Built from the local game, per patch. This avoids the most common failure of pre-built skin packages:
  breaking after a patch.
- Champion names are validated before they are used in any path, so a malformed name cannot escape the output
  folder.
- What the game does for a skin because of its id is not available: the match runs the generated skin under the
  default skin's id. The parts of this that are data are rebuilt from the installed game. Skin scripts that the
  game starts only for the owner's skin id stay off, and script logic is never edited.

## Testing

```powershell
cargo test -p bullet-classic
cargo xtask classic-probe Zed Ahri    # builds Classic Rift mods from the installed game
cargo xtask skin-audit                # generates every skin and chroma and reports defects
```

Unit tests sit next to their modules and need no game. Tests that read the installed game return early when they
do not find it, so a pass on a machine without the game proves nothing about them.
