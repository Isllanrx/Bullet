# boot

Everything between `main` and the running app: command line, startup checks, the tray and its actions, and the update hand-off.

In: command-line arguments, the user's folders, the installed game. Out: resolved paths, supervised tasks, the tray.

## Start order

`main.rs` runs: command line, folders and logging, single instance, relaunch for a sealed client, path discovery,
StarGate, injection check, services, tray, selection window, injection trigger. It ends with `Bullet ready` and the
time of each slow step.

## Modules

| Module | What it holds |
| --- | --- |
| `cli.rs` | Command-line modes that exit before the app starts (`--native-diagnostics`, `--uninstall-cleanup`, macOS patcher) |
| `startup/sealed/` | Restarts Bullet elevated when the client runs elevated and its lockfile cannot be read |
| `startup/star_gate/` | GitHub sign-in (device flow), the star check and its saved verification |
| `startup/injector.rs` | Chooses the provider at start, restores files a previous session left patched, refuses to start without a usable provider |
| `startup/library.rs` | Resolves and seeds the skin library, prewarms the game index and custom mods, starts the skin sync. The scan of every champion waits two minutes after the League client appears, so it does not compete with it for the disk |
| `startup/reports.rs` | Startup reports: profile, folders, settings, game build, engine files, retired files |
| `startup/update.rs` | The update question, the fallback to the download page, running the verified installer after shutdown |
| `tray/panel.rs` | Control panel links and tray events |
| `tray/facts.rs` | The system facts the control panel shows (autostart, tools, game, elevated League), read off the interface thread: the last value is returned at once and one probe refreshes it while the panel asks |
| `tray/repair.rs` | Repair skins, repair client, reset defaults, mark a problem, export diagnostics |
| `tray/tasks.rs` | Tray status, notices, update checks, activation listener, dropped-log monitor |

## Rules that must not break

- A second copy only brings the first one to the front and exits. Two copies would patch the same game files.
- Files left patched by an earlier session are put back before anything else touches them.
- A copy the setup did not install still starts while the League folder is unknown, and looks again later.
- A confirmed star is trusted for five days, so neither a start nor a queue needs GitHub inside that window. A clock
  set back ends the window.
- The installer runs only after supervised tasks have stopped.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Bullet stopped at startup: no usable injection provider was found` | The `diagnostics` field of the same line |
| `Bullet stopped at startup: a native engine file is not signed by Bullet's publisher` | Reinstall; the `file` field names it |
| `No injection provider yet: the League folder is not known; Bullet starts and looks for the game again when a skin is prepared` | Open League once |
| `Elevation declined; skins cannot load while the client holds its lockfile unreadable` | The user refused the prompt |
| `on-disk WAD patches from a previous session detected; restoring game WADs` | The previous session ended without cleaning up |
| `could not restore previous-session WAD patches; manual recovery may be needed` | Repair the game in the Riot Client |
| `Bullet startup cancelled: StarGate verification not completed` | The sign-in window was closed |
| `Could not create the system tray icon; Bullet has no visible UI and can only be closed from the Task Manager` | Explorer or shell problem |

## Tests

Inline modules in `startup/sealed/`, `startup/reports.rs` and `tray/`, plus `startup/star_gate/tests.rs`.

```powershell
cargo test -p bullet-app boot
```

Read next: [trigger](../trigger/README.md), [bullet-platform](../../../bullet-platform/README.md).
