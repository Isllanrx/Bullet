# diagnostics

What the control panel shows, what the diagnostics export contains and what the logs record about the machine.

In: app state, paths, the log folder. Out: the panel snapshot, a zip of evidence, host and resource log lines.

## Modules

| Module | What it holds |
| --- | --- |
| `control_panel/mod.rs` | The panel snapshot (status, party, game and tools found) and the elevated Riot client cleanup |
| `control_panel/export.rs` | The export: logs of the last three days, overlay and generated-skin manifests and screenshots, written as `.partial` then renamed |
| `control_panel/redact.rs` | Masks the profile path, every `Users\<name>` folder and UUIDs in exported text |
| `control_panel/repair.rs` | Repair skins and mods, repair the client, and their feedback text |
| `host.rs` | `Host profile`, `Storage profile` and `Resource sample` log lines |
| `native_integration/` | The `--native-diagnostics` snapshot |
| `startup.rs` | The verdict on the native engine files used by the startup check |

## Rules that must not break

- Nothing identifying leaves in an export. New text files added to it go through `redact.rs`.
- A half-written export never looks finished, hence the rename.
- A diagnostic never claims more than it checked: the native snapshot says rendering was not tested.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Some files could not be added to the diagnostics export` | A file was locked or unreadable |
| `Skipping oversized file in diagnostics export to stay within budget` | The export has a size cap |
| `The mods folder could not be read; the export carries no skin manifests` | Permissions on the data folder |
| `A native engine file could not be inspected; it is treated as missing` | Antivirus or permissions on `tools` |

## Reading a user's export

Search the logs for the path in [trigger](../trigger/README.md). `Resource sample` lines at `arm_end`, `game_start`
and `game_exit` show memory and disk pressure around the match.

## Tests

`control_panel/tests.rs`, `native_integration/tests.rs` and the inline modules in `host.rs` and `startup.rs`.

```powershell
cargo test -p bullet-app diagnostics
```

Read next: [game](../game/README.md) for the automatic export after a match.
