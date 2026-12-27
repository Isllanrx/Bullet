# bullet-inject: pipeline

Runs one injection: check the provider, build the overlay when the provider needs one, start the patcher and wait
until it is watching for the game.

## In and out

In: a `PipelineConfig` (provider, overlay paths, timeouts) and the list of mods. Out: an `OverlayProcess` and an
`InjectionStatus` published to the application state.

## Modules

| Module | Purpose |
| --- | --- |
| `mod.rs` | `InjectionPipeline`: `arm`/`arm_excluding` before the game starts, `execute` for the late path |
| `overlay.rs` | Builds or reuses the overlay and records its fingerprint |
| `spawn.rs` | Starts the provider and confirms the hook |
| `validation.rs` | Binary validation, integration checks and detection of games left from earlier |

## Rules that must not break

- Arm during champion select, before the game process exists.
- A game older than `SAFE_HOOK_WINDOW` (2 s) is not hooked mid-load: the arm waits for it to go away. The
  preference `hook a game that is already loading` (off by default) changes this.
- Process instances that ran before are not treated as the new game, so a hung game cannot block or receive an arm.
- The on-disk provider builds no overlay and does not wait for a loading game.
- Timeouts: build 300 s, armed signal 10 s, hook confirmation 40 s, late path 60 s in total (never above 180 s).
- A failed or partial overlay build invalidates the overlay cache.

## How it fails

| Line | Meaning |
| --- | --- |
| `Arming aborted: the patcher files failed validation` | Native or LTK files refused |
| `Arming aborted: the overlay could not be built` | See `Native overlay build failed` above it |
| `Arming aborted: the patcher could not be started` | Spawn error |
| `The patcher never reported that it is watching for the game; the skin will not load` | No armed signal; `exit_code` says if it died |
| `The game was already loading when the patcher became ready; it is not hooked mid-load. The skin loads when the game starts again (reconnect)` | Too late for this launch |
| `Hook not confirmed; resuming the game and reporting Unconfirmed` | Patcher armed but no hook line |
| `Game integration unavailable before filesystem or process operations` | The chosen provider cannot run here |

Success lines: `Patcher armed and watching for the game`, `Overlay built natively`,
`Overlay cache hit: fingerprint and base game WADs unchanged; skipping build`.

## Tests

`tests.rs` covers the hook states, timeouts and refusals.

```powershell
cargo test -p bullet-inject pipeline
```

## Read next

[provider](../provider/README.md), [injector](../injector/README.md), [build](../build/README.md).
