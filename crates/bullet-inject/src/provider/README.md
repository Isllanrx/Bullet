# bullet-inject: provider

A provider is one way of putting a skin into the game. This folder probes which ones can run, picks one, and
implements the on-disk provider that release builds use.

## In and out

In: the tools folders, the game folder and the `BULLET_PROVIDER` environment variable. Out: a `ProviderSelection`
and, on spawn, an `OverlayProcess` whose shutdown puts things back.

## Modules

| Module | Purpose |
| --- | --- |
| `mod.rs` | `InjectionProvider`: capabilities, binary validation and spawn for each kind |
| `selector.rs` | `ProviderSelector`: probe order and policy |
| `compat.rs` | `InjectorProvider` trait, the native engine and mock implementations |
| `ltk/` | LTK patcher providers, compiled only with the `ltk` feature |
| `ltk_off.rs` | The same interface without the feature: nothing is discovered or started |
| `on_disk/mod.rs` | `spawn_on_disk`: clean up, plan, write, hand back the session |
| `on_disk/plan.rs` | Uses a kept plan or plans now; decides when a plan is kept |
| `on_disk/compose/` | Builds one patch from one kept plan per independent mod |
| `on_disk/late/` | Prepares the skin name of the loading screen on its own thread; an arm waits at most 3 s for it once the skins are ready, never past the time the arm needs before the game starts, then applies them without the name |
| `on_disk/late/parts.rs` | With a game about to start, plans the mods that change other archives next to the skin and leaves them out when they are not ready in time |
| `on_disk/restore/` | Places the prepared game files and puts the originals back |
| `on_disk/restore/uninstall.rs` | The `bullet.exe --uninstall-cleanup` action |
| `on_disk/warm.rs` | `warm_plan` and `warm_spare`: plan before the arm without writing to the game |

## Plans and warm-up

`compose` puts a patch together from one kept plan for each independent mod, so adding a map or a font to a ready skin
plans nothing again. Only the missing part is planned, away from the slots the others already use. Mods that change
the same game archive, or that write the same slot, are planned together.

Recompressing the game text for the loading-screen name took 9 to 18 s on one user's PC. An arm therefore waits for
that plan at most 3 s after the skins are ready and applies them without it. A warm-up waits for as long as it takes,
and one that is cut short leaves the work to the arm.

`warm_plan` plans a pick without restoring anything or touching the game's files, keeps the plan for the arm, then
copies the archives the plan touches that have no prepared copy. One plan runs at a time, and nothing is copied while a
game process exists or an arm runs. `warm_spare`, for a mod that is installed but not selected, only plans: it copies
nothing and keeps the plan ranked below every selected one until an arm reads it.

## Uninstall cleanup

`--uninstall-cleanup` puts the game's original files back, then deletes `_bullet_sources` only when the folder carries
Bullet's file index, never following links.

| Exit code | Meaning |
| --- | --- |
| 0 | Clean |
| 2 | The game is open |
| 3 | Originals not restored; the record and the copies stay |
| 4 | Originals back, but a copies folder stayed |

## Selection

On Windows the automatic order is on-disk, LTF bridge, LTK standalone. On-disk needs `DATA/FINAL` in the game
folder. `BULLET_PROVIDER` forces one (`ondisk`, `ltf`, `standalone`, `native`, `macos`) or prefers one
(`prefer-ltf`, `prefer-standalone`). The native engine runs only when forced. Release builds leave the `ltk`
feature off, so both LTK providers report `this provider is not included in this build`.

## Rules that must not break

- The on-disk provider writes only before the game process exists. It checks before planning and again before
  writing: the game has already read its archives once it runs.
- A patch left by an earlier match is put back before anything new is planned.
- If the prepared game files cannot be placed, the skin is refused. It is never applied halfway.
- A placement abandoned by a cancelled arm is undone, and the next arm waits for it.
- A plan is kept only when every game archive was readable and the game did not change while planning. A plan the
  write step proved wrong is dropped.
- A warm-up writes nothing to the game files and skips when a patch of Bullet is still on them.

## The stub in `src/ltf`

`src/ltf/mod.rs` stands in for an optional private module. In a build of this repository alone `IS_LINKED` is `false`,
`sources::prepare` returns `Private module is not linked in this build`, so the on-disk provider refuses the skin, and
`spawn_ltf_patcher` returns `Private LTK bridge module is not linked in this build`. The other functions do nothing.
Everything else in the crate builds and its tests run without the private module.

## How it fails

| Line | Meaning |
| --- | --- |
| `Provider selected`, `No injection provider available` | Result of the probe; `rejected` carries each reason |
| `on-disk arming started`, `on-disk arming complete` | Start and success of an arm |
| `on-disk step refused: the game process already exists` | Too late for this game |
| `on-disk patch is empty; no WAD host slots found for the requested mods` | Nothing could be placed |
| `The patch could not be written; its plan is not kept and the next arm plans again` | Write failed because of the plan |
| `Game files were not prepared` (also `; the skin is refused instead of applied`) | Placement failed |
| `on-disk step done: patch left by an earlier match restored` | The previous match left a patch |
| `The game outlived the wait; the remaining patch stays for the next startup` | Restore postponed |
| `Original game files put back after the match` | Normal end |

## Tests

```powershell
cargo test -p bullet-inject on_disk
cargo test -p bullet-inject provider
```

## Read next

[pipeline](../pipeline/README.md), [wadalign](../build/wadalign/README.md), the crate [README](../../README.md).
