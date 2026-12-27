# transport

The connection to the party relay: choose a relay, join the room, announce the local pick, receive the other
members and reconnect.

In: the shared app state (picks, sharing consent, team) and a room. Out: `PartyPeer` entries and the party status
in the app state.

| Module | What it does |
| --- | --- |
| `client/` | The session loop (`mod.rs`), the DNS-over-HTTPS fallback (`doh.rs`), link state and log levels (`link.rs`), members and replay rejection (`members.rs`) |
| `config.rs` | Which relay to use: `BULLET_RELAY_URL` (comma separated), then `party.json` in the state folder, then the built-in default and its fallback |
| `protocol.rs` | Messages to and from the relay, the announcement inside the blob and its validation |

## Rules that must not break

- Nothing is announced until the player agrees to share (`party_share`).
- An announcement holds the PUUID, the display name, the champion, skin and chroma and the identity cosmetics. It
  is sealed, so the relay cannot read it, but every member of the room can.
- The member id in clear is random for each session. The same id is inside the sealed announcement, so a blob
  copied to another member is rejected.
- A sequence number that goes backwards is rejected as a replay.
- Peers are only candidates here. `verified_party_skins` in `bullet-core` checks each one against the real team
  before its skin is used.
- A full room is final: the client does not retry.

## How it fails

The retry delay doubles from 1 s to 30 s, with jitter. With fallback relays the client tries each before waiting.
In an outage the first failure is a warning, every tenth is info and the rest are debug (`BULLET_LOG=debug`).

| Log line | Meaning |
| --- | --- |
| `Party: joining the room` | The session loop started; has the relay host and a room id prefix |
| `Party: the relay is unreachable; retrying` | No connection; `status`, `kind` and `reason` say why |
| `Party: relay unreachable; failing over to backup relay` | Moving to the next relay |
| `Party: direct relay connect failed; trying DoH fallback` | The host is resolved through public DNS-over-HTTPS servers |
| `Party: DoH fallback exhausted` | No resolved address accepted the connection |
| `Party: the relay stopped answering` | No traffic although pings were sent |
| `Party: the relay refused us because the room is full; not retrying` | The room is at its member limit |
| `Party: a member's announcement was refused` | A blob failed to open or to validate |

## Tests

`client/tests.rs`, the tests in `config.rs` and `protocol.rs`, and `tests/relay_roundtrip.rs` and
`tests/relay_resilience.rs`, which start a local relay.

```powershell
cargo test -p bullet-party --test relay_roundtrip
```

## Read next

[`security`](../security/README.md), [`bullet-relay`](../../../bullet-relay/README.md) and the
[crate README](../../README.md).
