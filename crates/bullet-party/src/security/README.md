# security

Invite tokens and the room cipher: what turns a shared code, or a League lobby, into a room that only its members
can read.

In: a party code or the lobby's party id, and plaintext announcements. Out: a `PartyToken`, a room id for the relay
and sealed blobs.

| Module | What it does |
| --- | --- |
| `crypto.rs` | Derives the room id from the key and seals and opens blobs with XChaCha20-Poly1305 |
| `token.rs` | Generates, encodes and decodes party codes, derives a lobby token and checks expiry |

## Rules that must not break

- The relay only ever sees the room id and sealed blobs. The room id and the encryption key are SHA-256 hashes of
  the key with different labels, so the id does not reveal the cipher key.
- Every message gets a fresh random nonce. If the operating system cannot provide randomness, sealing fails and
  nothing is sent.
- A code expires after an hour (`TOKEN_TTL_SECS`), and one dated in the future is refused. An old invite must not
  stay usable.
- A lobby token is derived from the lobby's party id, so whoever knows that id can derive the room. It has no
  secret of its own.
- The key is never written to a log.
- `open` refuses an unknown blob version or an oversized ciphertext before it decodes anything.

## How it fails

Everything returns `PartyError`. A code is rejected with `invalid party code: ...` or
`party code expired ... s ago`. A blob that cannot be opened gives `encrypted payload rejected: ...`
(`authentication failed` means another room's key or a modified blob), and the client logs
`Party: a member's announcement was refused`. A sealing failure logs `Party: could not seal our pick for the room`.

## Tests

The tests are at the end of `crypto.rs` and `token.rs`; `tests/security_properties.rs` covers the crate from
outside.

```powershell
cargo test -p bullet-party
```

## Read next

[`transport`](../transport/README.md) for what travels inside the blobs, and the [crate README](../../README.md).
