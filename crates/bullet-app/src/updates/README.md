# updates

Learns that a newer release exists and installs it, verified, only with the user's consent.

In: the latest GitHub release of the repository in `Cargo.toml`. Out: a notice, a verified installer, a hand-off file.

## Modules

| Module | What it holds |
| --- | --- |
| `update_check/mod.rs` | Asks for the latest release after 15 s, then every 6 h; waits while a match is busy |
| `self_update/mod.rs` | Downloads the installer and `SHA256SUMS`, checks the Ed25519 signature `SHA256SUMS.sig` and the hash, stages it |
| `self_update/handoff.rs` | `handoff.json`: tells the next start whether the setup ran and the new version is in place |
| `ltk_update.rs` | Watches for a newer LTK Manager. Built only with the `ltk` feature |

The dialog and the launch of the installer are in [boot](../boot/README.md) (`startup/update.rs`).

## Rules that must not break

- The release signature is checked against the public key built into Bullet. An unsigned or altered download is never run.
- The installer is hashed again and held open right before it runs, so it cannot be swapped after verification.
- Drafts and pre-releases are never offered.
- `BULLET_UPDATE_CHECK=0` turns the check off.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Update check cannot reach GitHub; trying again soon` | Network; retried in 15 minutes |
| `Update check cannot read GitHub's latest release; updates will not be offered until this changes` | The release shape or API answer changed |
| `The pending update lock is poisoned; the verified installer is not run` | A panic elsewhere; restart Bullet |
| `The last update did not install; Bullet still runs the previous version` | The setup was cancelled or failed |

Success reads `Update downloaded` and, on the next start, `Bullet was reopened by the updater on the new version`.

## Tests

`update_check/tests.rs`, `self_update/tests.rs`, `self_update/handoff_tests.rs`.

```powershell
cargo test -p bullet-app update
```

Read next: [bullet-app](../../README.md), [boot](../boot/README.md).
