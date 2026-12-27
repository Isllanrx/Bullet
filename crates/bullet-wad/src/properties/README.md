# bullet-wad: properties

Parser and writer for the game's property files (`.bin`, `PROP` and `PTCH`): characters, skins, particles and the
list of other `.bin` files each one depends on.

## In and out

In: `.bin` bytes. Out: links, objects (class hash, key hash, body), a typed field tree, or new `.bin` bytes.

## Modules

| Module | Purpose |
| --- | --- |
| `prop/mod.rs` | `parse_prop_header`, `parse_prop_links`, `parse_prop_file`, `serialize_prop_file`, `is_prop` |
| `prop/tree.rs` | Typed field tree: `parse_fields`, `write_fields`, get, set and remove by field hash |
| `prop/tree/shapes.rs` | Field types learned from the installed game (`record_field_shapes`, `record_text_fields`) and `to_current_types`, which converts a mod's older fields |
| `prop/tree/widths.rs` | `hash_widths`: finds which hashes in a body are 8 bytes wide, so they are written back the same |
| `prop/fields.rs` | Find a field by path; set a top-level integer in place |
| `prop/flatten.rs` | Flatten an object to path and value; diff two objects |
| `prop/refs.rs` | List and remap hash and link references; repoint file references and path strings |
| `prop/split/` | `split_prop`: cuts one file into parts that add back up to the original |
| `prop/pad/` | `pad_prop_exact`: grows a file to an exact size with dummy objects |

## Rules that must not break

- Version below 2, bytes after the last object and values that do not fit their width are errors. A file that does
  not end where its own tables say is not understood well enough to rewrite.
- Parsing a `PTCH` file drops its 12 byte header: writing it again gives a plain `PROP`.
- Fields nest at most 64 deep, and counts larger than the remaining bytes are refused before allocating.
- `to_current_types` converts only fields whose class and name the installed game declares. A reference is turned
  back into text only when the text is known; an unknown class is left as it was.
- `split_prop` checks that the parts rebuild the input byte for byte, and only the first part keeps the links.

## How it fails

`WadError::InvalidProp` with the offset or the reason. Debug lines: `PROP header ends before the entry count`,
`PTCH header dropped; serializing this file again writes a plain PROP`, `Field path crosses a value that is not a
struct`. One warning: `Integer field has an unexpected type; left unchanged`.

## Tests

Tests sit beside each module (`prop/tests`, `prop/body_tests`, `prop/tree/tests.rs`); truncation and hostile input
cases are included.

```powershell
cargo test -p bullet-wad prop
```

## Read next

[archive](../archive/README.md), the crate [README](../../README.md).
