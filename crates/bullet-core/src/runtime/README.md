# runtime

The live state of the program and the tasks that change it. In: phase, champion, skin, team and party updates from the
other crates. Out: the `AppState` snapshot on a `watch` channel.

## Modules

| Module | What it does |
| --- | --- |
| `state/mod.rs` | `AppState`, the channel types and the champion, lobby, queue, team and identity transitions |
| `state/transitions.rs` | Overlay target, mod selection, party, injection status, phase, TFT and new-game reset |
| `phase.rs` | `GamePhase`: the client's gameflow names as one enum (`Finalization` comes from the champion select timer) |
| `supervisor.rs` | Starts every background task with a cancellation token and reports how it ended |
| `selection.rs` | Champion, skin and chroma id types and the base-skin check (`0` or `champion * 1000`) |

## Rules that must not break

- State changes only through the named transitions. A direct write would leave no place to look for it in a log.
- A new match (entering champion select, or lobby, matchmaking or ready check) clears the previous choice. Lobby
  picks made before champion select survive into it.
- No unsupervised `tokio::spawn`: a task that dies must be seen.
- Champion aliases, companions and skin forms are not tabled here; `bullet-classic` reads them from the game.

## How it fails

| Log line | Meaning |
| --- | --- |
| `Essential supervised task ended before shutdown; its work has stopped` | `spawn_essential` task returned (error) |
| `Supervised task ended before shutdown; its work has stopped` | `spawn` task returned early (warning) |
| `Supervised task panicked; its work has stopped` | Panic, with the message |
| `Supervised task did not stop when cancelled; aborted` | Still running after the 5 s shutdown grace |
| `New match: the skin chosen for the previous one was cleared` | The reset happened while a skin was chosen |

A `spawn_oneshot` task ends by design and logs at debug.

## Tests

```powershell
cargo test -p bullet-core state
cargo test -p bullet-core --test supervisor_watch
```

`state/tests.rs` and `state/lobby_tests.rs` cover the transitions; `tests/supervisor_watch.rs` checks that a task that
dies is reported at once, not at shutdown.
