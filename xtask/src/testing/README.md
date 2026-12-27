# testing

End to end and stress checks that are too heavy or too environment dependent for `cargo test`.

In: the installed game, or a release binary. Out: a report and an exit code.

| Module | What it does |
| --- | --- |
| `fuzz.rs` | `fuzz`: mutates real archives and property files into the parsers |
| `harness/` | `harness`: generates skins, builds the real overlay and checks every entry |
| `smoke.rs` | `smoke`: starts a release binary without tools, with wrong tools and with the right ones |

## Rules that must not break

- A parser answers bad input with a typed error. A panic is a failure.
- Unchanged overlay entries must keep the game's exact bytes, and a changed path must not disagree with another
  archive the game mounts.
- `harness` with no cases is a failure, not a pass.
- `smoke` skips the two scenarios without valid tools when the tools are installed under
  `%ProgramFiles%\Bullet\tools`, because the application would find those first.

## How it fails

- `fuzz` prints `FALHA <case>` lines and keeps the input that broke in a `bullet_fuzz_last` temporary folder. The
  run can be repeated with the printed seed: `cargo xtask fuzz <iterations> <seed>`.
- `harness` prints `-> <failure>` under the case and writes a report; `--champ <name>` limits it to one champion.
- `smoke` prints `FALHA <scenario>: <expectation>`. Without a tools folder it prints its usage and exits 2.

## Tests

These commands are tests themselves and have none of their own. The parser properties that run on every pull
request live in the crates.

```powershell
cargo xtask fuzz 2000 1
```

## Read next

The [command list](../../README.md).
