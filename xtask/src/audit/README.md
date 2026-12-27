# audit

Checks that compare what Bullet produces, or what the installer leaves behind, with the machine it runs on.

In: the installed game, the installed client, a folder of mods or an installed Bullet. Out: a report and an exit
code.

| Module | What it does |
| --- | --- |
| `client_audit/` | `client-audit` and `client-dump`: the client's skin data against the game and against Bullet's catalog |
| `form_audit.rs` | Renders each step of a skin's form cycle for the skin audit |
| `install_audit/` | `install-audit`: files and registry entries after installing or uninstalling |
| `mod_audit/` | `mod-audit`: runs the startup repair on copies of custom mods and checks every entry |
| `patch_check/` | `patch-check`: the quick read-only checks to run after a game patch |
| `skin_audit/` | `skin-audit`: generates every skin and chroma and reports defects |

## Rules that must not break

- The game is only read. Mods are copied to a temporary folder before they are repaired.
- An audit that cannot run fails. It never reports success with nothing checked.
- The list of shipped tools comes from `build/package`, so the install audit and the package cannot disagree.

## How it fails

A defect or a missing input gives exit code 1. Wrong arguments give exit code 2. Messages start with `[ERRO]` or
`[ERROR]`. The skin and harness reports are written to files whose path is printed at the end; change it with
`--out`.

`skin-audit` prints one line per champion with the number of findings. With `BULLET_LOG` set it also prints what
the generator did to each skin on stderr. `--keep <dir>` keeps the generated mods for inspection.

## Tests

`install_audit/tests.rs` covers the install rules with a fake registry, and `mod_audit/tally.rs` its totals. The
other audits need the installed game and have no unit tests here.

```powershell
cargo test -p xtask install_audit
```

## Read next

The [command list](../../README.md).
