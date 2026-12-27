# bullet-inject: injector

Starts and watches the external patcher process when a provider uses one, checks the files before running them,
and holds the macOS patcher. The on-disk provider uses `OverlayProcess` too, with no child process.

## In and out

In: host and DLL paths, the overlay folder, stdout and stderr of the host. Out: `PatcherSignal`s (`Armed`,
`Hooked`, `Failed`) and a clean stop.

## Modules

| Module | Purpose |
| --- | --- |
| `overlay_process/mod.rs` | `OverlayProcess`: wait for a signal, notice exit, shut down, hooks for restore |
| `overlay_process/io.rs` | Reads host output and stops the child |
| `overlay_process/native.rs` | Starts the native host (`bullet-br.exe`) and parses its failures |
| `overlay_process/ltk_host.rs` | Starts the LTK patcher host and drives it over stdin |
| `overlay_process/eol.rs` | Reads the DLL build limit and the game build date; detects a host-locked DLL |
| `trust/` | Checks the native engine signature against `BULLET_NATIVE_PUBLISHER` |
| `dll_validator.rs` | SHA-256 of files, used in the startup report |
| `macos_patcher/` | macOS only: Mach-O parsing and patching of the game process memory |

## Rules that must not break

- The child is killed if the handle is dropped without `shutdown`, so no patcher outlives Bullet's use of it.
- A `Hooked` signal that arrives while waiting for `Armed` satisfies the wait.
- A patcher that exited is not reused for the next game.
- In a build that pins `BULLET_NATIVE_PUBLISHER`, an engine file signed by anyone else, unsigned or with a broken
  signature is refused. An unpinned build warns once and does not check.
- Arming alone is not proof of a hook.

## How it fails

| Line | Meaning |
| --- | --- |
| `Native engine file is not trusted` | Signature refused |
| `This build pins no publisher for the native engine; its signature is not checked` | Unpinned build |
| `overlay::native-structured-error` | The native host reported a failure with a code |
| `LTK standalone host reported failure` | The LTK host refused or failed |
| `Patcher output unreadable; reader stopped` | Signals are lost from here on |
| `Overlay process dropped without shutdown; terminating it` | A caller skipped shutdown |
| `macOS Mach-O patch failed` | macOS only |

## Tests

```powershell
cargo test -p bullet-inject overlay_process
cargo test -p bullet-inject trust
cargo test -p bullet-inject macos_patcher
```

## Read next

[pipeline](../pipeline/README.md), [provider](../provider/README.md).
