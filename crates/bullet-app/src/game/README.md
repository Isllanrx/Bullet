# game

Tasks around a match: preparing the disk before it, accepting the ready check, and reading what the game reports
during and after it. None of them injects anything.

In: app state, the game folder, the game's local live data API and its log. Out: warmed files, log lines, exports.

## Modules

| Module | What it holds |
| --- | --- |
| `auto_accept.rs` | Accepts the ready check after 1.2 s when the option is on and the player has not answered; three attempts |
| `client_opening.rs` | Tells whether the League client opened less than 120 s ago; background disk work waits for it unless the player already goes to a match |
| `full_load/mod.rs` | Starts full loading with the app, holds the gate, then warms the shared game archives |
| `full_load/session/` | One warm-up: probe, window, League watch, Skip, shutdown and the `Full loading finished` line |
| `full_load/plan.rs`, `policy.rs` | Which files to read in which order (active map, common, UI, three recent champions, boot files) and the memory budget; pure |
| `full_load/reader.rs`, `recent.rs` | The single-thread read loop (4 MiB chunks) and `recent_play.json` |
| `prefetch/` | Reads the champion's and map's archives during champion select, within a memory budget, skipping what full loading covered |
| `live_game/` | Every 5 s during a match reads `https://127.0.0.1:2999`; afterwards reads the game log and exports diagnostics |
| `game_log_trace/` | Picks animation, mesh and skin lines out of the game log for the debug trace, leaving out anything identifying |
| `stats.rs` | Wins and losses of the current session |

## Rules that must not break

- Only read the game: its local API and its log files. Never its memory.
- Auto-accept waits after the ready check appears, because the client often refuses an accept sent at once. A player
  who answered or dodged meanwhile is left alone.
- While full loading runs, the injection trigger, the selection window session and the skin sync wait behind it.
  It waits itself while League is open, and then nothing is armed.
- The game log is filtered before it is written to Bullet's log: no roster lines, match ids or Riot IDs.
- A client left in `Reconnect` with no game process counts as a finished match, so a crashed game's log is read.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `League of Legends is already open; Bullet arms nothing and full loading waits for it to close` | Close League, then pick again |
| `Full loading finished` | Its outcome and reason fields: `memory`, `league_open`, `league_opened`, `game_dir_unknown`, `user` |
| `Live game data has not answered since the match started` | The local API is blocked or the game never loaded |
| `No game log was written for this match` | The game closed before writing one |
| `Game log error` | The game's own error, the first place to look after a crash |
| `Match found, but the automatic accept was not taken` | The client refused three times |

## Tests

`full_load/tests/`, `live_game/tests.rs`, `prefetch/tests.rs`, `game_log_trace/tests.rs`.

```powershell
cargo test -p bullet-app full_load
cargo test -p bullet-app live_game
```

Read next: [trigger](../trigger/README.md), [diagnostics](../diagnostics/README.md).
