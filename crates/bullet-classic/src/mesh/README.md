# mesh

Reads and writes the two model files of a champion and merges several forms into one. In: `.skl` skeletons and `.skn`
(version 4) skinned meshes. Out: the same formats. A mesh that nothing changes comes out byte for byte.

A match loads one model per skin. Forms that have their own mesh can only be switched when they are parts of one model.

## Modules

| Module | What it does |
| --- | --- |
| `formats/skeleton` | Parses and writes skeletons; joints are matched by the hash of their name |
| `formats/skinned_mesh` | Parses and writes skinned meshes, including meshes with a bone palette per submesh (more than 256 influences) |
| `merge/mesh_merge` | Merges the forms: shared bones by name, a skinning twin where a form binds a bone differently |

## Rules that must not break

- Offsets and counts read from a file are bounds-checked (`crate::binary`); a bad file is an error, never a panic.
- An unchanged mesh keeps its bytes; a skeleton keeps size and structure, with its padding written as zero.
  `cargo xtask mesh-roundtrip` checks both against the install.
- A merge that cannot be done is refused with a reason; the skin keeps its first form.
- Per-submesh bone palettes are kept as they are.

## When it fails

Errors are `ClassicError::Mesh` (`mesh or skeleton could not be read or written`). A refused merge logs
`A form of this skin uses another mesh or skeleton that cannot share one model with the others; the skin keeps its first form`
with the reason, for example `the forms are drawn at different scales`. The result of a merge is the `model` field of
the form cycle log line.

## Tests

```powershell
cargo test -p bullet-classic skeleton
cargo test -p bullet-classic skinned_mesh
cargo test -p bullet-classic mesh_merge
```

The caller is `generation/generator/forms/form_models.rs`; the parts and markers are in
[animation](../animation/README.md).
