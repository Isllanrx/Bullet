# bullet-app

The `bullet.exe` executable. It wires the other crates together, runs the tray application and contains the
logic that decides **what** to inject and **when**.

## Startup

1. **Single instance.** If Bullet is already running, the new process brings it to the front and exits.
2. **User and logging.** It resolves the signed-in desktop user and starts a daily rotating log in
   `%LOCALAPPDATA%\Bullet\logs`. Logging never blocks the app, and lines dropped under pressure are counted.
3. **Discovery and provider.** It finds the game install and chooses the injection provider. Release builds use the
   on-disk provider of `bullet-inject`, which needs the League folder. With no usable provider the start stops,
   except in a copy the setup did not install while the League folder is still unknown: that copy starts and looks
   for the game again when a skin is prepared. The LTK patcher paths run only in builds with `--features ltk`.
4. **Game build.** After a patch, cached overlays and locale data are thrown away.
5. **Warm-up.** Game files and the archive index are prepared in the background, so champion select does not wait.
6. **Services.** Supervised tasks start: the League client observer, the selection window session, party mode, the
   injection trigger and, if enabled, the skin library sync.

The details are in [src/boot](src/boot/README.md).

## The injection trigger

`trigger/mod.rs` is the heart of the app. In champion select it takes the skin chosen in Bullet's window for the
locked champion, waits for the choice to settle, gathers the generated skin, custom mods and checked party skins,
and asks `bullet-inject` to prepare them before the game starts.

The whole path, with the log line of each step, is in [src/trigger](src/trigger/README.md). Start there when a
skin did not show.

## What is inside

| Module | Purpose |
| --- | --- |
| `main.rs` | Startup order, lifecycle and shutdown |
| [`boot/`](src/boot/README.md) | Command line, startup checks, StarGate, tray actions, update hand-off |
| [`trigger/`](src/trigger/README.md) | What to inject and when |
| `trigger/warm/mod.rs`, `trigger/warm/plan.rs`, `trigger/warm/library/` | Pick warm-up: a skin chosen in the selection window before an arm can start (champion not known yet, lobby, reconnect screen), or the saved skin of a champion the player points at before the lock, is prepared and planned in the background once the choice has settled for 1.2 s, a custom skin over the base skin included. While the client is connected, with or without a lobby, champions with a selected custom skin are planned after it, one at a time, the champion on screen first and eight at most; these wait until the client has been connected for two minutes, so they do not compete with it for the disk while it opens, unless the skin is picked before. The pick on screen always goes first and one warm-up runs at a time. It stops when an arm is scheduled or starts, except when the arm is for the same skin: the plan then finishes and the arm reads it. Plans made with no lobby leave the party skins out. Installed mods that are not selected are planned last, one at a time, only while no match or champion select is on: 24 at most and 512 MiB of installed files in all, a folder mod counted by its files. Only their plan is made: no game archive is copied for them and their plan never removes the plan of a selected mod. What was planned is made again after a map change, a mod repair, a change in the installed mods or a disconnect, not after an arm; a champion whose plan failed is left alone until the next arm |
| [`selection/`](src/selection/README.md) | Catalog, selection window session, custom mods, saved choices, skin library sync |
| [`party/`](src/party/README.md) | Party rooms and the League lobby |
| [`game/`](src/game/README.md) | Auto-accept, full loading, champion select prefetch, live match data, statistics |
| [`diagnostics/`](src/diagnostics/README.md) | Control panel snapshot, diagnostics export, host facts |
| [`updates/`](src/updates/README.md) | Update check and verified self-update |
| `logging.rs` | Log setup (`BULLET_LOG`, `RUST_LOG`), dropped-line counter and the panic hook |
| `build.rs` | Embeds the icon and version details (two numbers, `1.2`); release builds also get a manifest that asks for administrator rights. It fails the build when they cannot be embedded |

## Supervised tasks

A task that is essential and ends logs an error (`Supervisor::spawn_essential`): the observer, tray, auto-accept,
party, selection session and injection trigger are started that way. A task that ends by design uses
`Supervisor::spawn_oneshot`, so its return is not reported as a stopped task.

## Logging

The default level is `info`. `error` means something was aborted, `warn` means something was degraded or
refused, `info` records a state change and `debug` holds the details. A line repeated in a polling loop is
treated as a bug: logs record what changed, not every check.

## Running

The release build asks for administrator rights, so run it from an elevated terminal.

```powershell
cargo run -p bullet-app --release
$env:BULLET_LOG = "debug"; cargo run -p bullet-app --release
```

## Testing

```powershell
cargo test -p bullet-app
cargo test -p bullet-app --test skin_pipeline
```

`tests/skin_pipeline.rs` (fixtures in `tests/support/`) builds a small, deterministic game install (Zed with a
legendary skin, its chroma, the shadow companion, animation graphs, a texture, a Summoner's Rift map that shares
the shadow and a TFT map) and a `.fantome` skin mod, then runs them through the production code: the skin
generator, mod import, catalog, staging, the compatibility check and the overlay builder. It then opens the
archives the game would mount and checks the result. No League client, login, match or network is needed. It
checks files, not rendering: how the skin looks in game is only visible in a real match.
