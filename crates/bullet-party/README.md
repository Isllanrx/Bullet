# bullet-party

Party mode: friends on the same team see each other's chosen skins. The players' machines never connect to
each other directly. They exchange encrypted messages through a relay, and the relay cannot read them.

## Where it sits in the flow

1. **Create a room.** The host generates an invite token that holds a random 32-byte key, the time it was
   issued and a random member id. The token is shared as text. It expires, so an old invite cannot be reused
   indefinitely.
   Friends in the same League lobby need no code: `PartyToken::for_lobby` derives the key from the lobby's party
   id, so everyone in that lobby lands in the same room.
2. **Join.** Every member derives two values from the key:
   - the **room id** (a SHA-256 of the key with a fixed label), which is the only thing the relay sees, and
   - the **encryption key** (a SHA-256 of the key with a different label).
   The relay never learns the key, so it cannot decrypt anything.
3. **Announce.** Only after the player agrees to share (`party_share`; a code room shares at once, a lobby room
   after the invite is accepted). Bullet seals the announcement with XChaCha20-Poly1305 and sends it to the room.
   It holds your PUUID, display name, champion, skin and identity cosmetics: the relay cannot read it, but the
   other members of the room can. On the wire, a member is identified by a random number that is new every
   session.
4. **Receive and verify.** Teammates' announcements are opened and passed to the app. A skin is used only when the
   sender is on your team and playing the champion announced. The skins then go into the same overlay as yours.

## What is inside

| Folder | Purpose |
| --- | --- |
| [`src/security`](src/security/README.md) | Party codes, room id derivation and the room cipher |
| [`src/transport`](src/transport/README.md) | Relay selection, the protocol and the client session |
| `src/error.rs` | Error type |

## Relays

- The public relay runs on Cloudflare Workers (`relay-worker/` at the repository root).
- `bullet-relay` is a Rust server that speaks the same protocol, for anyone who wants to host their own.

Encryption fails instead of panicking when the operating system's random generator fails, so nothing is sent.
Reconnects back off with jitter to spread them out. Member ids are random, non-zero and fit in 53 bits, so they
survive as a JavaScript number in the relay worker.

Rooms hold at most ten members, both teams of a match. An eleventh player is turned away with a "room full"
answer, and Bullet tells the user without retrying.

## Testing

```powershell
cargo test -p bullet-party
```

The integration tests start a local relay and run several clients against it.
