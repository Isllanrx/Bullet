# party

Connects party rooms (`bullet-party`) to the app state, the tray and the League lobby.

In: tray commands and the lobby in the app state. Out: teammates' picks and the party status in the state, dialogs.
The picks are applied by [trigger](../trigger/README.md) only after the team check.

## Modules

| Module | What it holds |
| --- | --- |
| `party_manager/mod.rs` | Commands (create, join, leave), the running connection and the room dialogs |
| `party_manager/lobby.rs` | Follows the lobby: joins its room, asks before sharing, closes it when declined or the lobby changes |
| `party_manager/rooms.rs` | Remembers codes this machine created, and sorts clicks queued while the join window was open |

## Rules that must not break

- A lobby room is joined for a lobby of two or more players, and picks are shared only after the player accepts,
  asked once another Bullet is in the room.
- A room the player joined by code is never replaced by the lobby room.
- Bullet refuses to join a room it created itself.
- While the join window was open, only Leave is honored from the queued clicks.
- Without randomness for the key or member id, the party does not start.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Party mode unavailable: no relay configured` | `BULLET_RELAY_URL` or the party settings in the state folder |
| `Party: no relay configured; the lobby room is not opened` | Same |
| `Party: the lobby invite closed unanswered; the queue started or the lobby changed` | Expected once the queue starts |
| `Party: the lobby changed; its room closes` | Expected on a new lobby |
| `Party join refused: the code is a room this Bullet created` | The player pasted their own code |
| `Entered party code refused` | Malformed or expired code; see the `error` field |

A teammate's skin that does not show is reported by the trigger: `Party skins not injected` or
`Some teammates' skins could not be prepared; they will look stock to you`.

## Tests

`party_manager/tests.rs`.

```powershell
cargo test -p bullet-app party_manager
```

Read next: [bullet-party](../../../bullet-party/README.md), [bullet-relay](../../../bullet-relay/README.md).
