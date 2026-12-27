# bullet-wad: meshes

Reads the parts of a `.skn` model that Bullet needs: the submesh names, and a way to drop the last submesh when a
model is slightly too large for a slot. It also rewrites an old text mesh (`.sco`) as a binary one (`.scb`).

## In and out

In: `.skn` or `.sco` bytes. Out: whether they are a model, the submesh names, a shorter model, or `.scb` bytes.

## Modules

| Module | Purpose |
| --- | --- |
| `skn.rs` | `is_skn`, `submesh_names`, `trim_skn_to_fit` |
| `sco.rs` | `is_sco`, `sco_to_scb`. The game ships no `.sco` mesh; the result is the `r3d2Mesh` 3.2 layout of `.scb` |

## Rules that must not break

- A mesh without a submesh table, or one whose numbers do not add up, yields no names and no trimmed copy. It never
  panics.
- `trim_skn_to_fit` removes only the last submesh that has geometry, and only when that submesh ends both the
  vertex and the index buffer, so nothing else points past the end. It gives up when one removal is not enough.
  Removing part of a model is visible in game; nothing outside this crate calls it today.

## How it fails

No log lines. `submesh_names` returns an empty list, `trim_skn_to_fit` returns `None` and `sco_to_scb` returns
`WadError::InvalidMesh`. The caller decides what to report.

## Tests

`skn/tests.rs` covers the trim conditions, every truncation and malformed headers; `sco/tests.rs` covers the
conversion and broken input.

```powershell
cargo test -p bullet-wad skn
```

## Read next

The crate [README](../../README.md). Submesh names are used when a mod's data files are converted to the current
types in `bullet-inject` and when skin forms are generated in `bullet-classic`.
