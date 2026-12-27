# connection

Finds the running League client, talks to its local API over REST and WebSocket, and turns its events into the
shared app state.

In: the client's lockfile (port and password) and its events. Out: game phase, champion select, lobby and local
player in the app state, plus an `LcuClient` other crates use to read and write the client.

| Module | What it does |
| --- | --- |
| `client.rs` | REST client with a 5 second timeout per request |
| `lockfile/` | Finds the client folder and the lockfile, falls back to the client's command line, builds the addresses, logs each outcome once |
| `observer/` | The loop that waits for the client, syncs the initial state, follows events and reconnects; `held.rs` decides what survives a lost connection |
| `request_log.rs` | Logs slow requests and the first failure of each kind |
| `tls.rs` | TLS connector for the WebSocket, for the client's self-signed certificate |
| `websocket.rs` | Event frames, subscribed topics and the reconnect delay |

## Rules that must not break

- Addresses are always `127.0.0.1`. Certificate verification is off for both REST and WebSocket because the client
  signs its own, so these connectors must never be used with any other host.
- Every request has a timeout. A client that is starting or closing can leave a request unanswered.
- Each problem is logged once, not on every retry. Waiting for a closed client must not fill the log.
- A champion select read on connect fills the state before events arrive, so starting Bullet in the middle of one
  still works.
- A lost connection keeps the champion, skin and phase. On reconnect another match id or no phase clears them, and
  without a client or a running game they expire after two minutes.
- A client closed in champion select clears them at once, so the game files go back. A game that starts while the
  client does not answer moves the state to the match; it is looked for once a second.

## How it fails

Reconnection starts at 1 s and grows to 15 s. Errors are `LcuError`.

| Log line | Meaning |
| --- | --- |
| `League Client not connected; waiting for it` | No usable lockfile; `Still waiting for the League Client` repeats every 5 minutes |
| `LCU connect failed; retrying while the client starts` | The lockfile exists but the API does not answer yet |
| `LCU ready` | Connected and synced |
| `LCU WebSocket session ended` | The event stream closed |
| `Could not sync the initial gameflow phase; ...` | The state may be stale until the next event |
| `LCU event frame could not be decoded; the client protocol may have changed` | A patch changed an event |
| `Slow LCU request` | A request took 2 seconds or more |

## Tests

Tests sit next to the code (`lockfile/tests.rs`, `observer/tests.rs`); `tests/lockfile_properties.rs` and
`tests/rigorous_lockfile_tests.rs` cover lockfile parsing. None needs a running client.

```powershell
cargo test -p bullet-lcu
```

## Read next

[`session`](../session/README.md) and the [crate README](../../README.md).
