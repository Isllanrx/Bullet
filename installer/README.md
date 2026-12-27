# installer

The Inno Setup script that builds `Bullet-Setup-<version>-x64.exe`.

In: the files `cargo xtask package` leaves in `dist\`, the icon, the licence and the notices. Out: the installer
in `dist\installer`.

| File | What it does |
| --- | --- |
| `bullet.iss` | The whole installer and uninstaller |
| `Languages/` | Translations that do not ship with Inno Setup |

## What it installs

`bullet.exe`, the two tools of the optional private module in `tools\`, the icon, `LICENSE.txt`, the third party
notices and `party.json`, under `Program Files\Bullet`. It needs administrator rights and Windows 10 or newer.

## What it changes on the system

- A Start menu entry, an optional desktop icon and an optional "start with Windows" entry (off by default).
- Removes compatibility layer flags set on `bullet.exe`.
- Sets `AllowDevelopmentWithoutDevLicense` to 1, which turns on Windows developer mode. The uninstaller does not
  turn it back off.
- Removes an older per-user copy in `%LOCALAPPDATA%\Programs\Bullet`.

## Rules that must not break

- The `AppId` never changes: updates and `install-audit` find the installed copy by it.
- `tools\` is emptied before the new files are copied, so no old tool stays behind.
- Uninstalling keeps `library`, `skins` and `custom_mods` unless the user says yes. A silent uninstall keeps them.
- A silent update started with `/relaunch=1` reopens Bullet, including the previous version when the update fails.
- A silent install does not write the language file, so the app keeps the language the user already has.

## How it fails

Setup logging is on; the log is in the temporary folder. Lines written by the script start with `Bullet:`, for
example `Bullet: update not installed; the previous Bullet was reopened from ...` or
`Bullet: client hook removal skipped; launcher not found: ...`.

## Tests

Check an install and an uninstall on a real machine:

```powershell
cargo xtask install-audit installed
cargo xtask install-audit uninstalled
```

The CI builds the installer only in the release workflow.

## Read next

[`xtask` build commands](../xtask/src/build/README.md) and the [workflows](../.github/workflows/README.md).
