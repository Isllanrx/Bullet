# bullet-wad: simd

Public byte-scanning and pixel kernels with an AVX2 path, used where a scalar loop was too slow.

## In and out

In: byte slices. Out: positions or a half-size image. No state, no I/O.

## Modules

| Module | Purpose |
| --- | --- |
| `scan_asm.rs` | `find_zero`, `find_u64_masked`, `find_byte_pair` (string table work in `bullet-classic`) |
| `pixel_asm.rs` | `downsample_bgra_2x`, used to make smaller copies of textures without mipmaps |

Other AVX2 kernels live next to their only user: `hashing/ascii_asm.rs`, `textures/dxt_asm.rs` and
`archive/align/xxh3_asm.rs`.

## Rules that must not break

- Every kernel checks `avx2` at run time and has a scalar path that gives the same result bit for bit. The tests
  compare both.
- These files and the three above are the only places that allow `unsafe`; the crate denies it elsewhere. Length
  checks happen before the pointers are taken.

## How it fails

No log lines. `downsample_bgra_2x` returns `None` for invalid sizes or short input.

## Tests

```powershell
cargo test -p bullet-wad simd
```

The benchmark `bench_simd_kernels_vs_scalar` is ignored by default.

## Read next

[textures](../textures/README.md), the crate [README](../../README.md).
