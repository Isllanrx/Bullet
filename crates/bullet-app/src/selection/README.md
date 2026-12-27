# selection

What the player can pick and what was picked: the champion's catalog, Bullet's selection window session, custom
mods and the saved choices.

In: the champion and lobby in the app state, the League client's asset data, the mods folder. Out: the injection
target in the state, catalog and preview data for the window, prepared mod folders.

## Modules

| Module | What it holds |
| --- | --- |
| `catalog/` | The skins, chromas and forms of a champion: names from the client, tiles and previews, Rift Classic from the game |
| `overlay_session/` | The loop between the window and the state: champion tracking, clicks, random, mods, import, previews |
| `mods_store/` | Custom mods by category (skins, maps, fonts, announcers, ui, voice), selection, staging, import, online mod search |
| `mod_repair/` | Rewrites installed custom mods for the installed patch and imports matching builds from the download folder |
| `skin_sync/` | Optional download of the skin library from the repository named by `BULLET_SKIN_SYNC` |
| `book_store.rs` | Versioned JSON books; an unreadable file is set aside, never overwritten |
| `historic_store.rs` | `historic.json`, the last choice of each champion |
| `preset_store.rs` | `presets.json`, the saved profiles |

## Rules that must not break

- The catalog offers only what can be produced. A selection that is not in the champion's catalog is refused, not guessed.
- The catalog never waits on the client: a silent client costs names, never the catalog. Rift Classic offers come
  from the installed game, not from the library.
- Chroma previews never hold the selection: they are fetched over one connection, 16 at a time, and pushed as they
  arrive, while clicks keep being handled.
- Changing champion drops the chosen target. A pick for another champion is stale.
- A mod's original files are kept before a repair rewrites it, so the repair can be redone on a later patch.
- Mod repair waits while a match is busy.
- A staged mod folder stays while in use. With 4 GiB free, up to three more are kept for ten minutes so switching
  back does not unpack again.
- Downloaded and imported archives are untrusted and are unpacked through the platform's safe extraction.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Selected entry is not in this champion's catalog; refusing to guess` | Stale click or a catalog built before a patch |
| `Selection arrived with no catalog loaded; ignoring it` | The catalog was not assembled yet |
| `Champion changed under the chosen skin; dropping the target` | Swap or bench pick |
| `The League client could not be reached; names and tiles fall back to ids` | Client API unavailable |
| `Mods outside a category folder are not offered; move each into skins, maps, fonts, announcers, ui, voice` | Mod dropped in the wrong folder |
| `Selected custom mod is no longer on disk; skipping it` | Deleted after it was selected |
| `Custom mod import refused` | The `error` field |
| `GitHub is throttling skin downloads; remaining files resume on next start` | Library sync rate limit |

## Tests

`overlay_session/tests/`, `catalog/tests.rs`, `mods_store/tests.rs`, `mods_store/kept/tests.rs`, the tests under
`mod_repair/` and `skin_sync/tests.rs`.

```powershell
cargo test -p bullet-app overlay_session
cargo test -p bullet-app mod_repair
```

Read next: [trigger](../trigger/README.md), [bullet-classic](../../../bullet-classic/README.md).
