# bullet-wad: archive

Reads and writes the containers Bullet handles (WAD v3, `.fantome`, `.modpkg`) and builds the "aligned chunks" that
let new bytes sit in a game archive slot without changing its size or checksum.

## In and out

In: files on disk or byte buffers from the game and from mods. Out: decoded entries, rebuilt WADs, or a chunk of
exactly the slot's stored size.

## Modules

| Module | Purpose |
| --- | --- |
| `wad/mod.rs` | `WadArchive`: parses a whole buffer, reads an entry decoded or as stored |
| `wad/file.rs` | `WadFile`: reads only the table of contents from disk, then single entries at their offsets; `toc_reads()` and `toc_bytes()` count tables read in the process |
| `wad/decode.rs` | Raw, gzip, zstd, chunked zstd (with the subchunk table) and redirection |
| `writer/mod.rs` | `WadWriter`: entries, header and table layout |
| `writer/output.rs` | Writes through `<name>.partial` and renames; returns `Unchanged` when the existing file already matches |
| `writer/game_copy.rs` | Keeps a byte copy of a game WAD (stamp file `<name>.base`) and writes a replacement-only mod over it |
| `writer/encode.rs` | How each mod entry is stored: zstd, or raw for audio banks |
| `fantome.rs` | Which WADs a `.fantome` targets and whether it has a manifest and content |
| `modpkg/mod.rs` | `.modpkg` version 1: `base_wads` reads the base layer, `all_wads` adds the other layers by priority |
| `align/chunk/mod.rs` | Zstd frame plus a skippable frame, or a raw chunk, sized to the slot with its XXH3 |
| `align/chunk/cache.rs` | Aligned chunks kept in memory (64 MiB) and on disk (`wad_chunks_v1`, 512 MiB) |
| `align/chunk/fit/` | Compression ladder; `warm.rs` remembers per slot the level that fit (`wad_levels_v1.txt`) |
| `align/chunk/stats.rs` | Per-thread counters of calls, cache hits and time |
| `align/constructions/` | Picks where the 16 or 32 solved bytes of an aligned chunk go, so the frame before them gets the most room: two 16-byte windows at the start of two tail stripes, a window in the last full block, the last 32 bytes, or the upper 32 bytes of the latest tail stripe that ends before the final stripe (a 262-byte slot then takes a 160-byte prefix instead of 64); `lanes.rs` solves the 32-byte windows |
| `align/bnk/` | Wwise banks: pad the header, retarget the bank id to the target path |
| `align/frame/` | Tells where a zstd frame ends and whether a slot holds a Bullet patch |
| `align/xxh3.rs`, `align/xxh3_asm.rs` | XXH3 internals used by the solver, with an AVX2 path and a scalar fallback |

## Rules that must not break

- Every offset, size and count from a file is checked against the real length, and allocation from a declared size
  is capped. A hostile file is a `WadError`, never a panic or an allocation abort.
- The writer keeps the game's signature, checksum and the stored bytes of unchanged entries. The game validates
  its archives; a recompressed copy can be rejected as corrupt.
- Duplicate payloads are merged by location or by the content actually written, never by the checksum recorded in
  a table of contents.
- An aligned chunk is accepted only if its XXH3 equals the slot's and it decodes to the payload, also when it
  comes from the cache.
- Slots under 241 bytes, and entries split in subchunks, are never offered as slots.
- A padded sound bank keeps its media aligned. Every bank of the game starts the payload of its `DATA` section on a
  16-byte offset. A bank is grown to its slot inside `BKHD` as far as keeps that offset, and the bytes left over,
  fewer than 16, go to the end of `DATA`.
- Large payloads stay in one zstd frame: the string table only fits its slot with long-distance matching, and
  independent smaller frames did not fit.

## How it fails

Errors are `WadError` (`src/error.rs`) and `AlignError` (`align/chunk/mod.rs`). Log lines to look for:

| Line | Meaning |
| --- | --- |
| `Unsupported WAD version`, `Buffer is not a WAD archive (bad magic)` | A patch changed the format, or the file is not a WAD |
| `WAD could not be opened`, `WAD subchunk table unreadable` | Archive or its subchunk table cannot be read |
| `WAD table of contents repeats path hashes; the last entry of each wins` | Odd table, still read |
| `{path_hash:016x} \| WAD entry could not be read` | One entry failed; the hash names it |
| `WAD rewritten`, `WAD written over game copy`, `WAD unchanged; not rewritten` | What a write did |
| `Aligned chunk disk cache folder not created; aligned chunks are not kept across restarts` | Cache only in memory |
| `Cached aligned bytes failed the size or content check; removed and rebuilt` (debug) | A bad cache file was dropped |

## Tests

Unit tests sit beside each module; `tests/format_properties.rs` and `tests/property_fuzz_tests.rs` damage and
truncate generated files.

```powershell
cargo test -p bullet-wad align
```

## Read next

[properties](../properties/README.md), [hashing](../hashing/README.md), the crate [README](../../README.md).
