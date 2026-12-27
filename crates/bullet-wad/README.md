# bullet-wad

Reads and writes the file formats League of Legends uses for its game data. This crate depends on no other Bullet
crate and does not need the game to be installed.

## Where it sits in the flow

The game stores almost all of its assets in `.wad.client` archives. Every step of building a skin goes through this
crate:

- the skin generator reads champion archives to extract a skin,
- the overlay builder and the on-disk planner read the game's archives and build the patched data,
- mod checks parse the game's data files to see what a mod refers to.

## Formats

- **WAD (version 3).** Header, table of contents and data. A file is named by the xxHash64 of its lowercase path.
  An entry is raw, gzip, a redirect, zstd or zstd split in chunks; all five are read.
- **BIN / PROP.** The game's property files. They also list the other `.bin` files they depend on.
- **.fantome** and **.modpkg.** Mod packages.
- **TEX / DDS** textures and **.skn** models, as far as Bullet needs them.
- **.sco** text meshes, only to rewrite them as `.scb`.

## Segments

| Folder | Purpose |
| --- | --- |
| [`src/archive`](src/archive/README.md) | WAD reader and writer, mod packages, slot alignment |
| [`src/properties`](src/properties/README.md) | BIN/PROP parser, serializer and type conversion |
| [`src/hashing`](src/hashing/README.md) | Path, property and content hashes, hash index |
| [`src/textures`](src/textures/README.md) | TEX and DDS conversion |
| [`src/meshes`](src/meshes/README.md) | Model submeshes and old text meshes |
| [`src/simd`](src/simd/README.md) | AVX2 scanning and pixel kernels |

`src/lib.rs` re-exports the modules flat (`bullet_wad::wad`, `bullet_wad::align`, `bullet_wad::prop`), and
`src/error.rs` holds `WadError`.

## Design rules

- Untrusted input never panics: it returns a typed error.
- Unchanged entries keep the game's compressed bytes, and a rebuilt archive keeps the game's header.
- A new major WAD version is reported as such, so a patch that changes the format reads that way in the log.

## Testing

```powershell
cargo test -p bullet-wad
```

The unit tests use small generated files. `tests/custom_skin_compatibility.rs`, `tests/format_properties.rs` and
`tests/property_fuzz_tests.rs` cover packages, round trips and damaged input. The `xtask` commands `wad-probe`,
`wad-types`, `wad-writer-probe` and `prop-roundtrip` run the same code against an installed game.
