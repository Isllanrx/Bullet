# bullet-core

The shared vocabulary of Bullet. Every other crate speaks in the types defined here, and this crate depends on
no other Bullet crate. It contains no `unsafe` code. Its only file access is the scan of the custom mod folders and
of the skin library.

## Where it sits in the flow

Everything Bullet knows at a given moment lives in a single `AppState` value: the game phase, your team, the
mods you selected, the injection status, who is in your party. The state is published through a Tokio `watch`
channel, so a reader always sees the latest complete snapshot and never a half-updated one. It changes through
named transitions, so a wrong value in a log has a short list of places that could have caused it.

## Source layout

| Segment | What is in it |
| --- | --- |
| [`src/runtime`](src/runtime/README.md) | `AppState` and its transitions, game phases, supervised tasks, ids |
| [`src/domain`](src/domain/README.md) | Skins, presets, history, lobby, party verification, custom mods, TFT, window messages |
| `src/env.rs` | The only list of `BULLET_*` environment variables |
| `src/error.rs` | `CoreError` |

The modules are re-exported flat by `lib.rs` (for example `bullet_core::state`, `bullet_core::mods`).

## Testing

```powershell
cargo test -p bullet-core
```

The tests need neither the game nor the client.
