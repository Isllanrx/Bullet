# generation

Builds mods from the archives of the installed game. In: the game folder, a champion alias, a skin or chroma number
and the output mods folder. Out: a mod folder (`WAD/`, `META/info.json`), here `std_<alias>_<skin>`.

## A store skin, in order (`StandardChampion::build_mod`)

| Step | Module | What happens |
| --- | --- | --- |
| 0 | `generator/store/aliases.rs`, `client_data.rs` | Champion id to a safe alias whose archive is installed |
| 1 | `generator/store/standard/mod.rs` | Open `Champions/<Alias>.wad.client`, read `skins/skinN.bin` |
| 2 | `store/standard/build.rs` | The parent skin comes from the bin's `skinParent`; the client's answer is a fallback |
| 3 | `generator/reuse.rs` | One build per folder at a time; a folder whose manifest key still matches is reused |
| 4 | `generator/slots/retarget.rs` | The skin object and its resolver move to slot 0, keeping the slot's classification and parent; links are kept |
| 5 | `generator/cycle/` | Forms: [animation](../animation/README.md) decides whether `Ctrl+5` can cycle them |
| 6 | `store/missing_clips.rs` | The skin's graph gets the spell clip names the default skin asks for |
| 7 | `store/state_variants.rs` | Looks the game picks by skin id while a spell lasts |
| 8 | `store/standard/special_look.rs` | Looks no game file explains, from fixed tables checked against the install |
| 9 | `store/standard/own_graph.rs` | A changed animation graph gets its own key and file, so the game's copy cannot replace it |
| 10 | `generator/baseskin/` | The slot-0 bin takes the default skin's name, mesh, skeleton and audio identity; voice banks are merged, and `candidates.rs` makes the skin's sounds answer to the names the default skin plays them by |
| 11 | `generator/rift/characters.rs` | Companions (pets, summons, forms) found in the champion's bins; each repeats steps 4 and 10, a chroma without one borrows its parent's |
| 12 | `generator/slots/record/`, `generator/publish.rs` | The facts of each bin go to `META/manifest.json`; the `.partial` folder is renamed into place |

Steps 6 to 9 are skipped when one form was baked into slot 0 (`build_mod_form`, used by `skin-audit`) and under the
test variant `BULLET_SKIN_GRAPH=slot0`.

## Other modules

| Module | What it does |
| --- | --- |
| `generator/mod.rs` | Shared paths, `skin_number`, `slot_identity`, re-exports |
| `generator/rift/classic.rs` | `ClassicChampion`: Classic Rift mod, the chosen skin into every given default slot |
| `generator/store/prewarm.rs` | Indexes companions of every champion ahead of champion select, one scan per archive |
| `generator/cleanup.rs` | Removes generated folders that can never be reused; folders Bullet did not write stay |
| `generator/forms/` | One form baked into slot 0, and the merged model of forms with their own mesh |
| `builder.rs` | Classic id offsets (champions 60000, skins 60000000) |
| `client_data.rs` | Reads the client's `rcp-be-lol-game-data` archives |
| `loading_name/` | Puts the skin's name in `lol.stringtable` of the language archive |
| `tft/` | Tacticians in `Companions.wad.client`; booms, portals and arenas as `catalogEntry` swaps in `Global.wad.client` |

## Rules that must not break

- Retargeting is a relocation: every `link` or `hash` that pointed at the old keys follows them; plain numbers do not.
- Every link of the source bin stays. Animations, effects and shared data live there.
- Never write `animations/skin0.bin` (except the test variant above): it replaces the base graph others use.
- Nothing is a fixed id or per-skin value unless it sits in a look table that is checked against the install.
- A failure in steps 5 to 8 logs a warning and leaves that part as the game ships it. Steps 9 and 10 fail the build.

## When it fails

`build_mod` returns `ClassicError`; the app logs it. Success logs `Standard skin mod generated directly from installed
game WAD` with `form_cycle`, `companions`, `companions_skipped` and per-step times. Also look for
`Generated skin reused; the game archive and Bullet are unchanged`,
`Companion skin not generated; it keeps its base look in this match`,
`Generated folder could not be put in place`, and for Classic `Rift Classic mod generated from the installed game`.

## Tests

`cargo test -p bullet-classic retarget` (or another module name). `store/standard/installed_game_tests` read the game
from `BULLET_GAME_DIR` and return early without it; `cargo xtask skin-audit` covers every skin and chroma.
