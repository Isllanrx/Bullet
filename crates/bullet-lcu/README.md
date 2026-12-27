# bullet-lcu

Talks to the League client. The client exposes a local API, the LCU, on `127.0.0.1`: a REST interface and a
WebSocket event stream. This crate is Bullet's only way of knowing what is happening in the client.

## Where it sits in the flow

1. **Connect.** When the client starts, it writes a lockfile with the port and a password for its local API.
   Bullet reads it and connects to `127.0.0.1` only. The client uses a self-signed certificate, so it is not
   verified.
2. **Observe.** Bullet subscribes to the gameflow and champion select events over the WebSocket and turns them
   into game phases and team rosters in the shared app state. If the connection drops, it reconnects with a
   delay that grows up to 15 seconds, so it never hammers a client that is restarting.
3. **Re-read before acting.** Just before the overlay is built, the current champion and selection are fetched
   again over REST instead of trusted from earlier events. This catches late changes such as an ARAM bench
   swap, a trade, or a lock in the final second.
4. **Register the skin.** The client is told which skin to show on your loading card. A skin you own is
   registered as itself. For a skin you do not own, the client only accepts the champion's default skin, so
   the card shows the default name while the skin itself still loads in game.

## What is inside

| Folder | Purpose |
| --- | --- |
| [`src/connection`](src/connection/README.md) | Lockfile, REST client, WebSocket and the observer loop |
| [`src/session`](src/session/README.md) | Champion select, lobby, skin data and skin registration |
| `src/error.rs` | Error type |

## Design notes

- **The client is the source of truth** for your champion, the game phase and the skins you own. Bullet does
  not rely on stale copies of that data.
- **The skin to inject is not taken from the client.** The client cannot express a skin you do not own, so
  the skin to inject always comes from Bullet's own selection window.
- **Logs record changes, not polls.** A phase change is logged once, and a repeated "waiting for the client"
  message is never written in a loop.

## Testing

```powershell
cargo test -p bullet-lcu
```

The tests use fixed payloads, so no running client is needed.
