# session

Reads champion select, the lobby and the client's skin data, and registers the chosen skin with the client.

In: LCU sessions and assets. Out: the local champion, skin and team in the app state, and the skin id shown on the
loading card.

| Module | What it does |
| --- | --- |
| `pick/champ_select.rs` | Champion select session: local player, pick, selected skin, team and finalization |
| `pick/live_selection.rs` | The final read of champion and skin just before the build, with a gameflow session fallback |
| `pick/lobby.rs` | Lobby queue and game mode, champions picked in the lobby, skins registered in the lobby slots |
| `skins/champion_assets.rs` | Skin, chroma and form lists from the client's game data |
| `skins/skin_registration.rs` | Chooses the id to register, sends it and verifies that the session shows it |

## Rules that must not break

- The champion and selection are read again right before injection. Events alone miss a bench swap, a trade or a
  lock in the last second.
- A skin that is not owned, or a chroma whose parent skin is not owned, is registered as the champion's base skin:
  the client refuses anything else. The injected skin still comes from Bullet's own selection.
- When several players locked the same champion and the local summoner is unknown, nothing is guessed.
- Assets larger than 1 MiB are rejected.

## How it fails

| Log line | Meaning |
| --- | --- |
| `Champ select updates keep arriving without the local player; the client schema may have changed` | The local player cannot be found |
| `Several players locked this champion and the summoner is unknown; refusing to guess` | No live selection |
| `The client accepted the skin but the session does not show it` | The loading card may not match |
| `The client refused the skin on both endpoints; the loading screen will not show it` | Registration failed |
| `The client refused the lobby slot skins; the loading screen may show another skin` | Lobby-pick registration failed |
| `LCU asset rejected: larger than the cap` | A champion asset was skipped |

A registration failure affects the loading screen only; the game files are prepared separately.

## Tests

Unit tests at the end of each file, on fixed payloads. No client is needed.

```powershell
cargo test -p bullet-lcu champ_select
```

## Read next

[`connection`](../connection/README.md) and the [crate README](../../README.md).
