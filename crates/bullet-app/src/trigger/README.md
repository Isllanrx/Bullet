# trigger

Decides what to inject and when, from champion select to the end of the match. Start here when a skin did not show.

In: the shared `AppState` (phase, champion, the target chosen in Bullet's window, mods, lobby, party).
Out: an armed patcher from `bullet-inject`, an `InjectionStatus` in the state, and a skin registration in the client.

## From champion select to the skin

Logs are in `%LOCALAPPDATA%\Bullet\logs`. Search for these messages in order. The first one missing is the broken step.

| Step | Log line |
| --- | --- |
| The trigger is running (it waits for full loading first) | `Injection supervisor initialized` |
| The client changed phase (`bullet-core`) | `Game phase changed` |
| Champion select reported the champion (`bullet-lcu`) | `Champ select: champion changed` |
| The target was chosen in the window (`selection/overlay_session`) | `Injection target chosen in the overlay`, `Saved skin restored as the injection target` or `Random skin rolled as the injection target` |
| The wanted skin changed | `The skin to arm for changed` |
| A build was scheduled after the debounce (250 ms first, 300 ms on a change, 50 ms on reconnect) | `Overlay build scheduled for the chosen skin` |
| Arming began (`arm_id` follows it through the log) | `Preparing the overlay for the chosen skin and mods, before the game starts` |
| The skin was registered in the client, in parallel (`bullet-lcu`) | `Registering the skin in champ select`, `Skin registered in champ select and verified in the session` |
| The mods were prepared | `Dynamic skin mod generated directly from installed game WAD` (or `Rift Classic mod ready`), then `Mods prepared for the overlay build, in merge order` |
| The provider was chosen (logged when it changes) | `Pipeline provider resolved` |
| The game files were prepared (`bullet-inject`) | `on-disk arming started`, `on-disk step done: the prepared game files are in place`, `on-disk arming complete` |
| Ready before the game | `Patcher armed; the game will be hooked as soon as it starts` |
| The game started | `Game entered in-game phase; completing the injection` |
| The champion was read again from the client | `Selection confirmed against the LCU before injecting` |
| The armed patcher was confirmed | `Injecting the skin chosen in the overlay`, `Injection completed from the pre-armed patcher` |
| The originals went back (`bullet-inject`) | `on-disk live file restore finished; the prepared copies stay open until the game exits` |
| The match ended | `Match ended; the injection session is reset`, `Patcher stopped and its overlay released` |

Lobby picks arm before champion select and log `Injecting the skin picked in the lobby for the champion this match gave`,
TFT logs `Injecting the TFT cosmetics armed in the lobby`. After the match, [game](../game/README.md) reads the game's
log: `Game log: skins the game loaded for this match`.

## Modules

| Module | What it holds |
| --- | --- |
| `lifecycle.rs` | The event loop: arm, disarm, game start, reconnect and match end |
| `arm/arm_key.rs` | `ArmKey`, the wanted skin, and the decision to schedule or disarm (pure functions) |
| `arm/arming.rs` | Builds and arms, re-reads the selection, registers the skin in the client |
| `arm/game_start.rs` | Confirms the armed patcher, or builds late when there is none |
| `session.rs` | Per-match flags, match clock, reconnect resume and patcher shutdown |
| `support.rs` | Debounce times, provider configuration, game folder, map prewarm, elevated client check |
| `live_restore.rs` | Schedules the provider's restore of the original files for a running match |
| `prepare/` | Turns a key into mod folders: generated or library skin, Classic, TFT, custom and party mods, compatibility check |
| `warm/` | Pick warm-up, which plans a skin before the arm (described in the [crate README](../../README.md)) |

## Rules that must not break

- Arm before the game process exists. The on-disk provider refuses to write once the game process exists.
- The target comes from Bullet's window. The client only confirms champion and phase, read again before injecting.
- With neither a League folder nor engine files, nothing is built and the player keeps the skin chosen in the client.
- Rift Classic takes no custom mod and is never registered in the client.

## How it fails

| Log line | Cause to check |
| --- | --- |
| `Skin injection is turned off; this pick will not be injected` | The option in the control panel |
| `Injection tools missing; this pick will not be injected and the client selection is left alone` | The League folder is not known and there are no engine files |
| `Could not generate dynamic skin from installed game WAD` | The `error` field; see [bullet-classic](../../../bullet-classic/README.md) |
| `Nothing could be prepared for this build; no overlay will be made` | The warnings just above it |
| `The patcher could not be armed; this pick is not retried until the selection changes, and the game-start path will build against the running game` | The `on-disk` lines above it |
| `on-disk patch is empty; no WAD host slots found for the requested mods` | The mods changed nothing the planner could place |
| `Game started before the patcher was armed; the skin will likely not load in this game process. Finishing the build for a reconnect` | Late pick or slow build (`total_ms`) |
| `No patcher was armed for this match; building the overlay against the running game. The hook may land after the game has already read its WADs, in which case the stock skin is what loads` | Late path. With the on-disk provider it ends in `on-disk step refused: the game process already exists`; reconnect to load the skin |
| `The armed patcher was built for another selection; rebuilding against the running game` | The pick changed at the last moment |
| `Refusing to inject: the chosen skin belongs to another champion` | A swap or bench change after the pick |

## Tests

`tests/`, `arm/tests.rs`, `prepare/compat/tests.rs`, `warm/*tests.rs` and inline modules in `session.rs`, `live_restore.rs`.

```powershell
cargo test -p bullet-app trigger
```

Read next: [bullet-inject](../../../bullet-inject/README.md), [selection](../selection/README.md).
