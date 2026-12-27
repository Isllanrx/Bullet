# domain

The rules about what the user chose, without UI, network or game access. In: user commands, the client's team and
party announcements, the mods and library folders. Out: validated choices the other crates act on.

## Modules

| Module | What it does |
| --- | --- |
| `skins/historic.rs` | The last skin used on each champion and whether it may be restored |
| `skins/presets.rs` | Skins pinned per champion, in named profiles with one active |
| `skins/library.rs` | Index of the skin library on disk, per champion, skin and chroma |
| `mods/mod.rs` | The ten mod categories, the current selection, its validation and fingerprint |
| `mods/scan.rs` | Reads the custom mod folders into the catalog |
| `play/lobby.rs` | Champions picked in the lobby (Swiftplay, Quickplay, Brawl) and the skin of each |
| `play/overlay.rs` | Messages between Bullet and its selection window |
| `play/identity.rs` | Profile identity loadout and its size limits |
| `play/party/` | Which party announcements to trust, and which lobby party to share a room with |
| `tft.rs` | TFT loadout (tactician, boom, portal, arena) with invalid swaps dropped |

## Rules that must not break

- A mod id is accepted only if it is listed in the slot it was sent for. A map id sent as the font is refused; the
  accepted part is applied and the refused part is returned to be logged.
- A mod folder is `META/info.json` plus a non-empty `WAD/` or `RAW/`, matched case-insensitively. `.fantome`,
  `.zip` and `.modpkg` archives are mods too. Descriptions are cut at 300 characters.
- A party announcement is accepted only for a teammate whose real champion matches. Refused: ourselves, two members
  claiming one player, not a teammate, wrong champion, our own champion, the base skin. The announced player id is not
  authenticated beyond the room key, so a key holder can at worst pick the skin shown for a teammate's real champion.

## How it fails

Bad input is refused, not guessed. Log lines:

- `Entries skipped: not a mod folder (META/info.json plus WAD/ or RAW/) nor an archive` (once per entry)
- `Mods folder could not be read`
- `Some skin folders could not be read; their chromas are not offered`
- `Skin library root could not be read; no skin will be offered`

## Tests

```powershell
cargo test -p bullet-core party
cargo test -p bullet-core mods
```

Tests sit next to the modules. The scan tests build their own folders.
