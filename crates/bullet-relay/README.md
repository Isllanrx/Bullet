# bullet-relay

A self-hosted party relay written in Rust. It speaks the same protocol as the public relay in `relay-worker/`,
so anyone who does not want to rely on the public relay can run their own.

## What it does

It keeps a set of rooms in memory. A room is identified by a 32-character hex id derived from the party key; the
key itself never reaches the relay. Each member of a room can publish one encrypted blob, and every change is
broadcast to the whole room. The relay cannot read the blobs. It only checks their shape and size and passes
them along.

Limits:

- at most **10 members** per room (both teams); an eleventh connection gets `409 Room is full`,
- at most **16** simultaneous connections per peer address,
- a WebSocket handshake has 10 seconds, and a connection that does not join within 15 seconds is closed with
  code 4008,
- at most **8 KiB** per message,
- at most **1024** simultaneous connections; beyond that a connection is refused and logged,
- a room disappears when its last member leaves.

Endpoints:

- `GET /room?key=<room id>`: WebSocket upgrade into a room,
- `GET /`: a small JSON health response, for uptime checks,
- a bad room key gets `400`, and a request that is not a WebSocket upgrade gets `426`.

## Running it

```powershell
cargo run -p bullet-relay --release
```

| Variable | Default | Meaning |
| --- | --- | --- |
| `HOST` | `0.0.0.0` | Address to listen on |
| `PORT` | `8787` | Port to listen on |
| `RUST_LOG` | `info` | Log level |

Put it behind a TLS terminator (a reverse proxy or tunnel) and point Bullet at it with `wss://`, either through
`BULLET_RELAY_URL` or through `party.json` in `%LOCALAPPDATA%\Bullet\state`. Plain `ws://` is only meant for
local testing.

The per-address limit uses the address of the TCP peer, not a forwarded header. Behind a reverse proxy every
client has the proxy's address, so the whole server is then limited to 16 connections.

`Ctrl+C` stops the server cleanly.

## Testing

```powershell
cargo test -p bullet-relay
```
