# bullet-wad: textures

Converts between the game's `TEX` container and `DDS`, and makes smaller copies of a texture so it fits a slot.

## In and out

In: `TEX` or `DDS` bytes. Out: the other format, a DXT5 copy, or a list of smaller copies.

## Modules

| Module | Purpose |
| --- | --- |
| `tex.rs` | `tex_info`: size, format and mipmap flag of a `TEX` header |
| `dds.rs` | `tex_to_dds`, `smaller_textures` (drops the top mip levels, or halves an image without mipmaps) |
| `dds/opaque.rs` | `opaque_bc3_as_bc1`: a DXT5 image with no transparent texel as DXT1, half the size |
| `dds/shrink.rs` | Halves a DXT5 image without mipmaps by decoding and encoding it again |
| `dds/resize.rs` | `resized_tex`: a BC1, BC3 or BGRA image without mipmaps at another size, as DXT5 |
| `dds/to_tex.rs` | `is_dds`, `dds_to_tex` for BC1, BC3 and 32-bit BGRA, without recompressing |
| `dxt.rs` | `encode_dxt5`, `bgra_tex_as_dxt5` |
| `dxt_asm.rs` | AVX2 parts of the DXT5 encoder |

## Rules that must not break

- `dds_to_tex` keeps the mip chain only when it is complete and both sides are powers of two, the only shape the
  game ships with mipmaps. Otherwise only the full-size image is written.
- Cube maps, volumes, block formats with sides not multiple of 4 and other pixel formats are refused, not guessed.
- `bgra_tex_as_dxt5` converts only a BGRA8 image without mipmaps and with sides multiple of 4. It loses quality, so
  the caller uses it only when the original does not fit.

## How it fails

`WadError::InvalidTexture` or `UnsupportedTexture` with the reason; `smaller_textures` returns an empty list and
`bgra_tex_as_dxt5` returns `None`. No log lines.

## Tests

```powershell
cargo test -p bullet-wad dds
cargo test -p bullet-wad dxt
```

## Read next

[simd](../simd/README.md), the crate [README](../../README.md). Old mod textures are converted by
`bullet-inject/src/build/old_textures`.
