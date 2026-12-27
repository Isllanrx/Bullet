# probes

Diagnostic commands that run the real code against the game and client on this machine. Use them when a unit test
is not proof enough.

In: an installed game (found automatically or given with `--root`). Out: printed measurements and an exit code.

| Module | What it does |
| --- | --- |
| `app.rs` | `client-probe`, `overlay-demo`, `ipc-probe`, `library-probe`, `catalog-demo` |
| `classic.rs` | `classic-probe`: builds Rift Classic mods |
| `mesh.rs` | `mesh-roundtrip`: skinned meshes and skeletons read and written back |
| `wad/` | `wad-probe`, `wad-types`, `wad-writer-probe`, `prop-roundtrip` |
| `wadalign/` | `game-index`, `wadalign-probe`, `wadalign-audit`, `wadalign-donors` |

## Rules that must not break

- No probe writes into the game folder.
- A round trip that differs, an entry that does not decode or a run with nothing to check is a failure.
- A new claim about a file format should be proven here against the installed game before the application relies
  on it.

## How it fails

Exit code 1 with a `[FAIL]`, `[ERRO]` or `[ERROR]` line, for example `[FAIL] <alias>: cannot open champion WAD`.
`Jogo nao encontrado` means no game was found: open the League client or pass `--root`.

Some are slow on a hard disk. `wadalign-donors` reads every property file of the game.

## Tests

The probes have no unit tests; running them is the test. Run one at a time, with League closed.

```powershell
cargo xtask wad-types
```

## Read next

The [command list](../../README.md) and [`bullet-wad`](../../../crates/bullet-wad/README.md).
