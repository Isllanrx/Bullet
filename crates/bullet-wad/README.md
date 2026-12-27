# bullet-wad

Reads and writes the file formats League of Legends uses for its game data. This crate depends on no other
Bullet crate and is independent of the game being installed.

## Where it sits in the flow

The game stores almost all of its assets in `.wad.client` archives. Every step of building a skin overlay goes
through this crate:

- the skin generator reads champion archives to extract a skin,
- the overlay builder reads the game's archives and writes the modified copies,
- mod checks parse the game's data files to see what a mod refers to.

## Formats

**WAD (version 3).** An archive with a header, a table of contents and the file data. Files are identified by
the xxHash64 of their lowercase path instead of by name. Each entry is stored in one of five ways: raw,
gzip, a redirect to another path, zstd, or zstd split into chunks. The chunked zstd form covers more than half
of the game's entries, and all five are supported.

**BIN / PROP.** The game's property files, which describe characters, skins, particles and so on. They also
list other `.bin` files they depend on. Bullet uses that list to find out whether a mod still fits the current
patch.

**.fantome.** The community mod package, a zip that holds WAD content and metadata.

**Hash index.** Maps path hashes back to readable paths, which makes diagnostics and some lookups possible.

## What is inside

| File | Purpose |
| --- | --- |
| `archive/wad/mod.rs` | WAD reader: open a whole archive or just its table of contents, read an entry decompressed or as stored |
| `archive/wad/decode.rs` | Decompression of WAD entries: gzip, zstd and zstd split by a subchunk table |
| `archive/wad/file.rs` | `WadFile`: reads entries straight from an archive on disk at their offsets; `toc_reads()`/`toc_bytes()` count every table of contents read from disk in the process, for callers' summary lines |
| `archive/writer/mod.rs` | WAD writer used to build overlays; `insert` hands back the entry it replaced, and a table field that does not fit WAD v3.4 is a `TooLarge` error |
| `archive/writer/output.rs` | Writes the built WAD to a file (through a `.partial` file) or to memory, copying runs of source bytes |
| `archive/writer/game_copy.rs` | Keeps a byte-for-byte copy of a game WAD and writes a replacement-only mod over it |
| `archive/writer/encode.rs` | Picks how each mod entry is stored (raw or zstd), as the mod tools write them |
| `properties/prop/mod.rs` | BIN/PROP parser and serializer, including the list of linked files; walks every field of an object (`flatten_fields`, `diff_fields`, `field_value`) with bounded depth for the byte-level records; the installed game's field types are learned in `tree/shapes.rs` (`record_field_shapes`), which also converts the fields of a mod to them (`to_current_types`) |
| `properties/prop/fields.rs` | Finds a field by path and sets a top-level integer field in place |
| `properties/prop/flatten.rs` | Flattens every field to a path and value, and diffs two objects field by field |
| `properties/prop/refs.rs` | Lists and remaps every hash and link reference inside an object |
| `properties/prop/tree.rs` | Typed field tree of an object: parse a body into fields and write it back, with lookups and in-place edits by field name |
| `properties/prop/tree/shapes.rs` | Field shapes read from the game, used to retype a stale mod's strings as file references |
| `textures/dds/to_tex.rs` | Converts a `.dds` texture (BC1, BC3 or 32-bit BGRA) to the game's TEX container without recompressing it. The mip chain is kept only when it is complete and both sides are powers of two, the only shape the game ships with mipmaps; otherwise the full-size image goes alone. Any other format is `UnsupportedTexture` |
| `hashing/hash.rs` | Path hashing (xxHash64) and content checksums (XXH3) |
| `archive/fantome.rs` | Reading `.fantome` packages |
| `archive/modpkg/mod.rs` | Reading `.modpkg` packages (league-mod format v1): the table index is streamed, only the `base` layer is mounted, each chunk is bounds-checked and its XXH3 verified, and a zstd chunk whose frame is invalid or does not match its declared size is an error, a duplicate path is counted and logged, and the stored bytes pass through as WAD chunks |
| `hashing/hash_index.rs` | Hash-to-path lookup table; a bad magic or inconsistent table is `InvalidHashIndex` and an unknown format version is `UnsupportedIndexVersion` |
| `archive/align/chunk/mod.rs` | Aligns a payload into a game slot: zstd frame plus a skippable frame whose tail is solved so the slot keeps its size and XXH3 checksum; every result decodes back to the payload |
| `archive/align/constructions/mod.rs` | Picks where the 16 or 32 solved bytes of an aligned chunk go, so the frame before them gets the most room: two 16-byte windows at the start of two tail stripes, a window in the last full block, the last 32 bytes, or the upper 32 bytes of the latest tail stripe that ends before the final stripe (a 262-byte slot then takes a 160-byte prefix instead of 64); `lanes.rs` solves the 32-byte windows |
| `archive/align/chunk/cache.rs` | Aligned-chunk cache keyed by slot size, checksum and payload content, in memory (64 MiB, least recently used) and on disk (`wad_chunks_v1`, 512 MiB, oldest first); a disk entry is used only after it decodes to the payload and matches the checksum |
| `archive/align/chunk/fit/mod.rs` | Compression ladder that finds the first zstd level (or long-distance setting) whose frame fits the slot |
| `archive/align/chunk/fit/warm.rs` | Remembers per slot the setting that fit last time (`wad_levels_v1.txt`) and tries it first |

## Design notes

- **Untrusted input never panics.** Every offset and length read from a file is checked against the file's
  real size. A truncated or malicious archive returns a typed error and never crashes Bullet.
- **The writer keeps the game's own bytes.** When an entry is copied unchanged, the writer keeps the exact
  compressed bytes the game shipped with and does not decompress and recompress them. The game validates its
  archives. A recompressed copy can be rejected as corrupt even when the content is identical, so keeping the
  original bytes is what lets the overlay load.
- **Duplicates are found by real content.** When the writer merges identical data, it compares the bytes it
  actually wrote. It never trusts the checksum recorded in the game's table of contents.
- **Strict property files.** A PROP version below 2 is refused and bytes after the last object are an error: a
  file that does not end where its own table says is not one this parser understands. Serializing fails
  instead of truncating a value that does not fit its on-disk width.
- **Format changes are legible.** A WAD with a new major version is reported as such, so a patch that changes
  the format reads as that in the log instead of "the skin did not load".
- **Aligned chunks are cached by content.** Aligning a payload into a slot is the slow part of arming (the 20 MB
  `lol.stringtable` needs zstd level 17 with long-distance matching, about 2.5 s). The result is kept by slot and
  payload content, so the same skin arms again from the cache, also after a restart. Splitting large payloads into
  several zstd frames was measured and rejected: independent frames of 1, 4 or 8 MiB never fit the stringtable slot,
  which only fits a single frame with long-distance matching by about 1%.
- **Writes are atomic and sequential.** `X.wad.client` is written as `X.wad.client.partial` first; payloads read
  from files are laid out in file and offset order so reads stay sequential. Audio banks (`.bnk`, `.wpk`) are
  stored uncompressed like the game stores them; `r3d2` followed by a model or animation tag is not audio.
- **A padded sound bank keeps its media aligned.** Every bank of the game starts the payload of its `DATA` section
  on a 16-byte offset. A bank is grown to its slot inside `BKHD` as far as keeps that offset, and the bytes left
  over, fewer than 16, go to the end of `DATA`.
- **Text meshes are converted.** The game ships no `.sco` mesh; `sco_to_scb` rewrites one as the `r3d2Mesh` 3.2
  layout of `.scb`.

## Testing

```powershell
cargo test -p bullet-wad
```

The unit tests use small generated archives. The `xtask` commands `wad-probe`, `wad-types` and
`wad-writer-probe` run the same code against every archive of an installed game.
