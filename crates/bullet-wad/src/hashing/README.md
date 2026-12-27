# bullet-wad: hashing

Turns names into the hashes the game's files use. A wrong hash does not fail: it silently addresses nothing.

## In and out

In: paths, property names, file contents. Out: `u64` path hashes, `u32` property hashes, content checksums and a
hash-to-path table.

## Modules

| Module | Purpose |
| --- | --- |
| `hash.rs` | `wad_path_hash` (xxHash64 of the lowercase path), `relative_path_hash`, `mount_name`, `prop_key_hash` (FNV-1a 32 of the lowercase name), `content_checksum` |
| `ascii_asm.rs` | ASCII lowercase with AVX2 and a standard fallback |
| `hash_index.rs` | `HashIndex` and `HashIndexBuilder`: a sorted binary table (`BHSH`, version 1) from hash to path |

## Rules that must not break

- Paths are lowercased before hashing, because the game hashes lowercase paths.
- `relative_path_hash` reads a 16 hex digit file stem as the hash itself. Mod folders name files that way when the
  path is unknown; hashing the text instead would point at a file that does not exist.
- `HashIndex::parse` checks order and string bounds before any lookup.

## How it fails

A bad magic or an inconsistent table is `WadError::InvalidHashIndex`; another format version is
`UnsupportedIndexVersion`. A lookup whose stored string is not UTF-8 logs `Hash index string is not UTF-8` at debug
level. Nothing outside this crate calls `HashIndex` today.

## Tests

```powershell
cargo test -p bullet-wad hash
```

## Read next

[archive](../archive/README.md), the crate [README](../../README.md).
