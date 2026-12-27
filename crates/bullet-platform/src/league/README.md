# league

What Bullet knows about the League install and client: where the game is, which build it is, how the client runs.

In: running processes, Riot Client metadata, the user's chosen folder. Out: the game folder, the game build, the
client window position, the client's settings.

## Modules

| Module | What it holds |
| --- | --- |
| `paths/` | Game, engine and data folders. Re-exported as `paths` |
| `game_choice.rs` | The folder the user chose (`game_dir.txt`) and the folder last seen running (`game_dir_seen.txt`) |
| `game_version.rs` | The build time of the installed game, read from the PE headers only, recorded in `game_patch.json` |
| `client_window/` | Finds the client window and places the selection window beside it |
| `client_settings.rs` | Turns off the client's own crash reporting in `LeagueClientSettings.yaml`; nothing calls it today |
| `sealed_client/` | Recognises an elevated client whose lockfile cannot be read, and Tencent installs |

## Rules that must not break

- The game folder comes from discovery, in this order: a running game or client process, the folder the user chose,
  the one the Riot Client registered, the folder last seen. Never a fixed drive letter.
- A folder counts only with the game executable and its `DATA` folder.
- Engine files are looked for in `BULLET_TOOLS_DIR`, `tools` beside the executable, the install folder's `tools`
  and the data folder's `tools`.
- A damaged build record is overwritten, or every later patch would go unnoticed.
- A lockfile the client is still writing is never read as a sealed client.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `League install not found` | The `reasons` field; open League once or choose the folder |
| `The game folder chosen by the user is no longer a League install; ignoring it` | Moved or reinstalled |
| `Recorded game build unreadable; treating this build as first seen` | Damaged `game_patch.json` |

A working start logs `League install discovered` with its `source`.

## Tests

`paths/tests.rs` and the inline modules of the other files.

```powershell
cargo test -p bullet-platform paths
```

Read next: [os](../os/README.md), [boot of bullet-app](../../../bullet-app/src/boot/README.md).
