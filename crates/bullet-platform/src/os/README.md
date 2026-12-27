# os

Operating system services: one instance, files, processes, rights and protection of local data. Windows and macOS
code sit behind the same names.

In: calls from the other crates. Out: typed results and `PlatformError`.

## Modules

| Module | What it holds |
| --- | --- |
| `instance/single_instance.rs`, `activation.rs` | One running Bullet, and a second launch asking the first to come forward |
| `storage/fs/` | Atomic writes and safe archive extraction |
| `storage/preferences.rs` | On/off options kept as small files in the state folder |
| `storage/vault/` | Sealing local data for the current user (DPAPI on Windows) |
| `storage/disk/` | Kind of disk behind a path, and the fixed drives of the machine |
| `system/launch/process/` | Process discovery and image paths |
| `system/launch/desktop.rs` | Which desktop a process is on, its command line, ending it |
| `system/launch/elevation/` | UAC prompts, unelevated launch, clearing run-as-admin flags |
| `system/launch/autostart.rs` | Start with the system |
| `system/authenticode/` | Signature verification of executables |
| `system/identity/` | Version strings, PE version, install discovery from the registry, the user's profile folder |
| `system/profile/` | Host, volume and process usage facts for the logs |
| `system/memory.rs` | System memory and background thread priority |
| `system/watch/` | Waiting for a change in folders; nothing calls it today |

## Rules that must not break

- Files are written atomically, so a crash never leaves half a state file.
- Archives are untrusted: parent traversal, symbolic links, too many entries and oversized output are refused.
- A preference that cannot be read takes its default.
- Release builds of `bullet.exe` require administrator rights (manifest in `bullet-app/build.rs`). Restarting the
  Riot Client goes through the unelevated launch, so it does not inherit them.

## Preferences

| File | Default |
| --- | --- |
| `injection.json`, `random_skin.json`, `in_client_ui.json`, `notifications.json` | on |
| `auto_accept.json`, `hook_loading_game.json` | off |
| `reduce_motion.json` | off; a reset follows the system setting |

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Another Bullet instance holds the single-instance lock` | Expected on a second launch |
| `Target file is locked (likely an antivirus scan); retrying` | Followed by `Atomic write gave up after exhausting every retry` when it never clears |
| `Preference file unreadable; the default applies` | Damaged or locked file |
| `State folder unavailable; the preference keeps its default` | Permissions on the data folder |
| `Aborted extraction: cumulative size limit exceeded (zip bomb)` | Refused archive; sibling messages name the other reasons |
| `UAC prompt declined` | The user said no |
| `Authenticode signature not trusted` | Altered or unsigned file |
| `DPAPI could not open sealed data` | Data sealed by another user or machine |

## Tests

`storage/fs/tests.rs`, `storage/fs/archive/tests.rs`, `storage/vault/tests.rs`, `system/authenticode/tests.rs`,
`system/watch/tests.rs` and inline modules.

```powershell
cargo test -p bullet-platform
```

Read next: [league](../league/README.md), [ui](../ui/README.md).
