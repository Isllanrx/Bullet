# bullet-app

The `bullet.exe` executable. It wires the other crates together, runs the tray application and contains the
logic that decides **what** to inject and **when**.

## Startup

1. **Single instance.** If Bullet is already running, the new process brings it to the front and exits.
2. **User and logging.** It resolves the signed-in desktop user and starts a daily rotating log in
   `%LOCALAPPDATA%\Bullet\logs`. Logging never blocks the app, and any lines dropped under pressure are counted.
3. **Discovery.** It finds the game install and Bullet's injection tools (`bullet_launcher.exe` and `bullet_bridge.dll`, shipped
   by the installer in the `tools` folder). Missing tools stop the start and ask the user to reinstall Bullet,
   except in a copy the setup did not install while the League folder is still unknown: that copy starts and
   looks for the game again when a skin is prepared.
   The LTK patcher paths (Mod Manager bridge warm-up and pre-warm, Mod Manager version warning, LTK Manager update
   check, bridge shutdown on exit) run only when built with `--features ltk`; release builds leave them off.
4. **Game build.** It reads the installed game build. After a patch, cached overlays and locale data are thrown
   away.
5. **Warm-up.** The index of the game's archives is built in the background, so champion select does not have
   to wait for it.
6. **Services.** It starts the supervised tasks: the League client observer, the selection window session, party
   mode and, if enabled, the skin library sync.

## The injection trigger

`trigger/mod.rs` is the heart of the app. It watches the shared state and, during champion select:

1. works out the skin you want, from the selection window and the champion you have locked,
2. waits briefly for the choice to settle before acting (250 ms for the first choice, 300 ms after a change,
   50 ms when rearming for a reconnect),
   so quickly scrolling through skins does not start a build each time,
3. gathers the mods: the generated skin, your custom mods and your party members' skins (only the ones that
   pass the team check),
4. drops custom mods that no longer fit the current patch,
5. asks `bullet-inject` to build the overlay and arm the injector before the game starts.

## What is inside

| File | Purpose |
| --- | --- |
| `main.rs` | Startup, tray, lifecycle and shutdown |
| `boot/startup/library.rs`, `boot/startup/reports.rs` | Startup steps: the skin library and its seeding, prewarming the game index and custom mods, the profile, game build and native engine file reports |
| `boot/startup/update.rs` | The update question (Yes/No, once per version), the fallback to the download page, and running the verified installer after shutdown |
| `boot/startup/injector.rs` | The startup injection tools check: missing tools stop the start with a message that asks to reinstall Bullet, except in a copy the setup did not install while the League folder is unknown |
| `boot/startup/star_gate/` | StarGate: the GitHub sign-in (device flow), the star check and its saved verification. A confirmed star is trusted for five days: inside that window neither a start nor a queue asks GitHub, so an expired GitHub token or no network does not bring the sign-in back. After five days the next start (or the next queue, in a copy left running) checks online and renews the window. The verification is sealed for the Windows user (`vault`) and records the latest start it saw; a clock set back before that start ends the window and forces the online check |
| `boot/tray/panel.rs`, `boot/tray/tasks.rs` | The control panel links, the tray status and actions (including the "mark a problem" log marker and the diagnostics export), and the supervised tasks the tray starts (notices, Bullet's own update check, activation) |
| `boot/tray/facts.rs` | The system facts the control panel shows (autostart, tools, game, elevated League), read off the interface thread: the last value is returned at once and one probe refreshes it while the panel asks |
| `trigger/mod.rs` | Decides when to build and arm, and with which mods; holds the audited tool hashes |
| `trigger/arm/arm_key.rs`, `trigger/arm/arming.rs`, `trigger/arm/game_start.rs` | What to arm (keys, wanted skin, decision), arming and registering the patcher, and the game-start confirmation and late injection |
| `trigger/prepare/paths.rs` | Resolves the game, tools, library, mods and overlay folders (`ResolvedPaths`) |
| `trigger/prepare/mods.rs` | Prepares the mods for an arm: library packages, generated store and Classic skins, party skins, custom mods and their compatibility check |
| `trigger/prepare/compat/` | Compatibility check of the custom mods at the arm; `record.rs` remembers the result per mod in `mods_checked.json` until the mod, the game or the rules change |
| `trigger/prepare/skins.rs` | Prepares the skin itself: Classic party skins and aliases, and the store skin generated from the installed game. A library package is used only when the game cannot generate the skin or the library download (`BULLET_SKIN_SYNC`) is on |
| `trigger/warm/mod.rs`, `trigger/warm/plan.rs`, `trigger/warm/library/` | Pick warm-up: a skin chosen in the selection window before an arm can start (champion not known yet, lobby, reconnect screen) is prepared and planned in the background once the choice has settled for 1.2 s, a custom skin over the base skin included. While the client is connected, with or without a lobby, champions with a selected custom skin are planned after it, one at a time, the champion on screen first and eight at most; these wait until the client has been connected for two minutes, so they do not compete with it for the disk while it opens, unless the skin is picked before. The pick on screen always goes first and one warm-up runs at a time. It stops when an arm is scheduled or starts, except when the arm is for the same skin: the plan then finishes and the arm reads it. Plans made with no lobby leave the party skins out. Installed mods that are not selected are planned last, one at a time, only while no match or champion select is on: 24 at most and 512 MiB of installed files in all, a folder mod counted by its files. Only their plan is made: no game archive is copied for them and their plan never removes the plan of a selected mod. What was planned is made again after a map change, a mod repair, a change in the installed mods or a disconnect, not after an arm; a champion whose plan failed is left alone until the next arm |
| `selection/overlay_session/mod.rs` | Drives the selection window: sends it the catalog, receives the user's choice |
| `selection/overlay_session/choice.rs`, `selection/overlay_session/mods.rs`, `selection/overlay_session/preview.rs`, `selection/overlay_session/import.rs` | The session's commands, historic, presets and random choice; mods panel; chroma previews; mod import |
| `selection/catalog/mod.rs` | Builds the list of skins and chromas for a champion, from the local library or from the client |
| `selection/catalog/classic.rs`, `selection/catalog/preview.rs` | The Classic Rift catalog and the chroma preview downloads |
| `selection/mods_store/mod.rs` | Custom mod folders, the saved selection and preparing the selected mods |
| `selection/mods_store/import.rs`, `selection/mods_store/stage.rs` | Importing a mod archive, and staging the selected mods (including `.modpkg` unpacking) |
| `selection/mods_store/kept/mod.rs` | Which extracted mod folders survive the pruning that follows staging: the ones in the current selection, the ones used in the last two minutes, and up to three more used in the last ten minutes while the drive has 4 GiB free, so the next arm does not extract the same archive again |
| `selection/mod_repair/mod.rs` | At startup, checks every custom mod against the installed game and remembers each verdict per game executable and repair rule revision (`COMPAT_REVISION` in `bullet-inject`) |
| `selection/mod_repair/repair_one/` | Rewrites a mod the relink makes compatible. The author's original stays in `state\mod_originals` through every later repair, each repair starts from it, and it comes back when no repair is needed. A file the user replaced is the new original; the older backup moves to `state\mod_originals_replaced` |
| `selection/mod_repair/files.rs`, `selection/mod_repair/restore.rs` | Mod package discovery, stamps, backups and verdict files; restoring the originals and forgetting verdicts without forgetting which files Bullet wrote |
| `selection/mod_repair/imports/` | Checks and repairs a mod right after it is imported, while the client is idle |
| `selection/historic_store.rs` | Remembers the last skin used on each champion |
| `selection/preset_store.rs` | Saves the skin presets and profiles |
| `selection/book_store.rs` | Reads and writes those saved books, setting an unreadable file aside instead of overwriting it |
| `party/party_manager/mod.rs` | Connects party mode to the app state and the tray |
| `party/party_manager/lobby.rs` | Follows the League lobby: opens the room of a lobby with two or more players, asks the player before sharing picks (in the lobby or after a match), closes the room when the invite is declined or the lobby changes, and dismisses an invite left open once the queue starts |
| `party/party_manager/rooms.rs` | Remembers the codes this machine created so it refuses to join its own room, and sorts the party clicks queued while the join window was open (only Leave is honored) |
| `selection/skin_sync/mod.rs` | Optional download of a skin library from a GitHub repository the user names in `BULLET_SKIN_SYNC` (`owner/repo`); there is no built-in source |
| `game/live_game/mod.rs` | During a match, reads the game's local live data API every five seconds (roster skins, skin changes, events) and, after the match, the game's own log (skins loaded, errors). A client left in `Reconnect` after the game process is gone counts as a finished match, so the log of a crashed game is read too; only reads, never touches the game |
| `game/live_game/data.rs`, `game/live_game/logs.rs` | Parsing the live data API, and the game log, screenshots and diagnostics exports after a match |
| `updates/update_check.rs` | Reads the latest published release from GitHub 15 s after launch and every six hours, and hands a newer one to the update question once; the control panel shows it too. Off with `BULLET_UPDATE_CHECK=0` |
| `updates/ltk_update.rs` | Mod Manager (LTK) release check. It only runs with the opt-in `ltk` feature; release builds never start it, and the control panel hides the LTK Manager notice and the "Select LTK Manager" button |
| `updates/self_update/mod.rs` | Verifies and stages an update: the release assets, the Ed25519 signature of `SHA256SUMS` against the embedded release key, the installer's SHA-256, staging under `state/update` |
| `game/full_load/mod.rs` | Full loading (opt-in): runs at start and again when turned on in the control panel, turns light loading off while on, the gate that holds arming, the overlay, the background prewarm and the skin sync until the warm-up ends, the files it already read (the champion-select prefetch skips them), the recent map and champions it plans from, and its tray notices |
| `game/full_load/session/mod.rs` | One warm-up: the guard (HDD only, League closed, enough free memory), the blocking window, the League process watch every 250 ms, Skip and shutdown, and the single `Full loading finished` log line |
| `game/full_load/plan.rs`, `game/full_load/policy.rs` | Which game files to read and in which order (active map, Common, Global, UI, the on-disk plan's WAD tables, the three most recent champions, small boot files), the memory budget, the stop rules and the progress math; pure |
| `game/full_load/reader.rs`, `game/full_load/recent.rs` | The single-thread read loop (4 MiB buffer, normal priority, stops within one chunk, re-checks free memory every 256 MiB) and `recent_play.json` |
| `game/auto_accept.rs` | Accepts the ready check after a short delay when the option is on, only if the player has not answered meanwhile |
| `game/game_log_trace/mod.rs` | Picks the animation, mesh and skin lines out of the game log for the debug trace after a match, leaving out roster and match-id lines and anything with a Riot ID |
| `diagnostics/startup.rs` | The native engine verdict behind the startup check: a missing or unsigned engine file refuses the start and names the files |
| `diagnostics/control_panel/mod.rs` | Turns the app state into the control panel's snapshot: status lines, party line, game and tools found |
| `diagnostics/control_panel/export.rs`, `diagnostics/control_panel/redact.rs` | The diagnostics export: a zip of the last three days of logs, the overlay and generated-skin manifests and any screenshots, written as `.partial` then renamed; `redact.rs` masks the user's profile path, every `Users\<name>` folder and UUIDs in the text files before they are zipped |
| `trigger/support.rs` | Helpers for the trigger: turns the League client's crash reporting off so the injector checks archives lazily, waits for the match to end, and logs a changed wanted skin once |
| `logging.rs` | Log setup and level handling (`BULLET_LOG`, `RUST_LOG`), the dropped-line counter and the panic hook that writes a panic's thread, location and message to the log |
| `build.rs` | Embeds the icon, the version details shown in the file properties, and the manifest that keeps Bullet running without administrator rights |

## Design notes

- **Without the injector nothing is built, and the base skin is not registered in the client**: registering it
  would take the player's own skin away for nothing. Missing tools are reported once per match, and a client
  skin that diverges from the registered one is answered once per value the player causes, never once per tick.
- **The catalog never waits on the client.** The client lookup is best effort: a silent client costs names,
  never the catalog. For Rift Classic, what can be offered is decided by the installed game's `jade_*` tree,
  not by the library. A chroma preview's asset path stays on the Rust side; the page only learns that a
  preview exists and asks for it by id.
- **Chroma previews never hold the selection.** When a champion's catalog is sent, every preview it offers
  is fetched from the client with one connection, four at a time, and pushed to the page as it arrives.
  The session loop only polls that stream, so a `Select` is handled at once even while previews are still
  coming; hovering a chroma whose preview is not there yet waits for the stream instead of fetching it again.
- **A supervised task that is essential and ends logs an error**, not a warning (`Supervisor::spawn_essential`): the observer, tray, auto-accept, party and the injection trigger are started that way. A task that ends by design (the custom mods notice) uses `Supervisor::spawn_oneshot`, so its return is not reported as a stopped task.
- **Auto-accept waits a moment** after the ready check appears: the client refuses an accept sent on the very
  first phase event about as often as it takes it. If the user accepted, declined or dodged meanwhile, nothing
  is sent.
- **Party mode does not start without randomness**: when the operating system's random generator fails,
  nothing secret can be made.
- **The game build is read from the executable's PE headers only** (a few hundred bytes) and compared with the
  last run; an unknown game folder is not an error.
- **`build.rs` fails the build** when the resources cannot be embedded: an executable without the icon, the
  version details (shown with two numbers, `1.2`) and the `requireAdministrator` manifest must never ship.

## Logging

The default level is `info`. `error` means something was aborted, `warn` means something was degraded or
refused, `info` records a state change and `debug` holds the details. A line repeated in a polling loop is
treated as a bug: logs record what changed, not every check.

## Running

```powershell
cargo run -p bullet-app --release
$env:BULLET_LOG = "debug"; cargo run -p bullet-app --release   # with detailed logs
```

## Testing

```powershell
cargo test -p bullet-app --test skin_pipeline
```

`tests/skin_pipeline.rs` (fixtures in `tests/support/`) builds a small, deterministic game install (Zed with a legendary skin, its chroma, the
shadow companion, animation graphs, a texture, a Summoner's Rift map that shares the shadow and a TFT map) and a
`.fantome` skin mod, then runs them through the production code: the skin generator, mod import, catalog,
staging, the compatibility check and the overlay builder. It then opens the archives the game would mount (the
overlay file where one exists, the game's otherwise, as the injector redirects them) and checks the result.
No League client, login, match or network is needed. It checks files, not rendering: how the skin looks in game
is only visible in a real match (see `docs/build-and-ci.md`, "Test layers").
