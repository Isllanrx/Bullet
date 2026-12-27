# lint

The project rules that clippy cannot express. `cargo xtask check` runs them first.

In: the source files. Out: a list of offending files and lines, or nothing.

| Module | What it does |
| --- | --- |
| `adr008.rs` | `adr008`: every discarded `Result` needs a `// ignore-ok: <reason>` |
| `comment_lexers/` | Finds comments in each language without touching strings |
| `comments/` | `comments`: fails on comments, or removes them with `--strip` |
| `file_size/` | No Rust or Slint file over 400 lines and no folder with more than 5 of them |

## Rules that must not break

- An ignored error hides the cause of a failure in production, so each one is justified where it happens.
- Explanations belong in documentation. The only comment allowed is a one-line tool directive.
- `--strip` writes a file only if it lexes again with the same directives and the same code lines. The removed text
  is saved to `target/comments-removed.md`, or to the file given with `--report`.
- A path that cannot be read counts as an offender, and finding no files at all is an error, so a broken sweep does
  not pass.
- The comment check covers files git tracks and new files that are not ignored. The other two sweeps walk `crates`
  and `xtask`; only Rust is checked for discarded results, and only Rust and Slint for size.

## How it fails

Each sweep prints an `[ERROR]` header and one line per offender, then exits 1:

- `Error-handling sweep: ... discarded Result(s) without a // ignore-ok: <reason>, or unreadable path(s):`
- `Comments in code (...); explanations belong in docs/, crate READMEs or ADRs:`
- `File size sweep: ... file(s) over 400 lines or folder(s) over 5 ...`

## Tests

`comments/tests.rs` and `file_size/tests.rs`.

```powershell
cargo test -p xtask comments
```

## Read next

The [command list](../../README.md).
