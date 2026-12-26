# bullet-relay

A self-hosted party relay written in Rust. It speaks the same protocol as the public relay in `relay-worker/`,
so anyone who does not want to rely on the public relay can run their own.

## What it does

It keeps a set of rooms in memory. A room is identified by a 32-character hex id derived from the party key; the
key itself never reaches the relay. Each member of a room can publish one encrypted blob, and every change is
broadcast to the whole room. The relay cannot read the blobs. It only checks their shape and size and passes
them along.

Limits:

- at most **5 members** per room (one team); a sixth connection gets `409 Room is full`,
- at most **8 KiB** per message,
- at most **1024** simultaneous connections; beyond that a connection is refused and logged,
- a room disappears when its last member leaves.

Endpoints:

- `GET /room?key=<room id>`: WebSocket upgrade into a room,
- anything else answers with a small JSON health response, which is handy for uptime checks.

## Running it

```powershell
cargo run -p bullet-relay --release
```

| Variable | Default | Meaning |
| --- | --- | --- |
| `HOST` | `0.0.0.0` | Address to listen on |
| `PORT` | `8787` | Port to listen on |
| `MAX_CONNECTIONS_PER_IP` | `16` | Simultaneous connections accepted from one address |
| `RUST_LOG` | `info` | Log level |

Put it behind a TLS terminator (a reverse proxy or tunnel) and point Bullet at it with `wss://`, either through
`BULLET_RELAY_URL` or through `party.json` in `%LOCALAPPDATA%\Bullet\state`. Plain `ws://` is only meant for
local testing.

Behind a reverse proxy or tunnel every user reaches the relay from the proxy's address, so the per-address limit
applies to all of them together and the 17th connection is refused. Set `MAX_CONNECTIONS_PER_IP` to the number of
connections the relay should serve (1024 at most are accepted in total) and limit each user at the proxy. The relay
does not read `X-Forwarded-For` or similar headers: any client can write them.

`Ctrl+C` stops the server cleanly.

## Testing

```powershell
cargo test -p bullet-relay
```
