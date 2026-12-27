# build

The commands that check, version, sign and package the project.

In: the workspace and, when configured, an optional private module. Out: a pass or fail, `dist\` and the installer.

| Module | What it does |
| --- | --- |
| `check.rs` | `check`: the sweeps, formatting, clippy and tests, in the same order CI uses |
| `package/` | `package` and `installer`: locked release build, checksums, default `party.json`, Inno Setup |
| `signing.rs` | `release-key` and `sign-sums`: the Ed25519 signature of `SHA256SUMS` |
| `version/` | `set-version`: writes `major.minor.0` into `Cargo.toml` and `Cargo.lock` |

## Rules that must not break

- A package never ships incomplete: a missing relay binary or a missing tool stops the command.
- With the private module, the build places it over the public stub in `crates/bullet-inject/src/ltf`, keeps the
  stub in `target/ltf-public-stub` and puts it back when done. If a build is killed, do not commit anything under
  `src/ltf`; the next run restores the stub first.
- `BULLET_REQUIRE_LTK` makes a missing module an error, so a release cannot silently ship without it.
  `BULLET_LTK_DIR=none` builds the public sources only.
- The private signing key is written only outside the repository, and `sign-sums` refuses a key that does not match
  the public key in the application.
- `set-version` restores `Cargo.toml` if the lock file cannot be written.

## How it fails

Every command exits with a non-zero code and a `[ERROR]` line, for example
`bullet-relay.exe was not built under target/; the package would ship without it`. `check` given an unknown part
prints `check: unknown part '...'; use lint, test or nothing for both.` and exits 2.

The installer needs Inno Setup 6, found in Program Files or through the `ISCC` variable.

## Tests

`package/tests.rs` and `version/tests.rs`.

```powershell
cargo test -p xtask version
```

## Read next

The [command list](../../README.md) and the [installer](../../../installer/README.md).
