use super::dxt_asm::{BlockBounds, try_block_bounds, try_project_16};
use super::tex::{TEX_BGRA8, TEX_DXT5, TEX_HEADER, tex_info};

fn to_565(c: [i32; 3]) -> u32 {
    let r = ((c[0] * 31 + 127) / 255) as u32;
    let g = ((c[1] * 63 + 127) / 255) as u32;
    let b = ((c[2] * 31 + 127) / 255) as u32;
    (r << 11) | (g << 5) | b
}

fn from_565(v: u32) -> [i32; 3] {
    let r = (v >> 11) & 31;
    let g = (v >> 5) & 63;
    let b = v & 31;
    [
        ((r * 255 + 15) / 31) as i32,
        ((g * 255 + 31) / 63) as i32,
        ((b * 255 + 15) / 31) as i32,
    ]
}

fn gather_block(bgra: &[u8], width: usize, bx: usize, by: usize) -> [u8; 64] {
    let mut pixels = [0u8; 64];
    let stride = width * 4;
    let base = by * 4 * stride + bx * 16;
    for ly in 0..4 {
        let src_off = base + ly * stride;
        if let Some(row) = bgra.get(src_off..src_off + 16) {
            pixels[ly * 16..ly * 16 + 16].copy_from_slice(row);
        } else {
            for lx in 0..4 {
                let off = src_off + lx * 4;
                if let Some(px) = bgra.get(off..off + 4) {
                    let dst = ly * 16 + lx * 4;
                    pixels[dst..dst + 4].copy_from_slice(px);
                }
            }
        }
    }
    pixels
}

fn scalar_bounds(pixels: &[u8; 64]) -> BlockBounds {
    let mut a0 = 0u8;
    let mut a1 = 255u8;
    let mut high = [0u8; 3];
    let mut low = [255u8; 3];
    let mut any_shown = false;
    for i in 0..16 {
        let off = i * 4;
        let b = pixels[off];
        let g = pixels[off + 1];
        let r = pixels[off + 2];
        let a = pixels[off + 3];
        a0 = a0.max(a);
        a1 = a1.min(a);
        if a > 0 {
            any_shown = true;
            high[0] = high[0].max(r);
            high[1] = high[1].max(g);
            high[2] = high[2].max(b);
            low[0] = low[0].min(r);
            low[1] = low[1].min(g);
            low[2] = low[2].min(b);
        }
    }
    if !any_shown {
        return BlockBounds {
            a0,
            a1,
            high: [0, 0, 0],
            low: [0, 0, 0],
            any_shown: false,
        };
    }
    BlockBounds {
        a0,
        a1,
        high,
        low,
        any_shown: true,
    }
}

fn encode_block_with(pixels: &[u8; 64], use_simd: bool, out: &mut Vec<u8>) {
    let bounds = if use_simd {
        try_block_bounds(pixels).unwrap_or_else(|| scalar_bounds(pixels))
    } else {
        scalar_bounds(pixels)
    };
    let a0_u8 = bounds.a0;
    let a1_u8 = bounds.a1;
    let high_u8 = bounds.high;
    let low_u8 = bounds.low;
    let any_shown = bounds.any_shown;
    let a0 = i32::from(a0_u8);
    let a1 = i32::from(a1_u8);
    let span = (a0 - a1).max(1);
    let mut a_bits: u64 = 0;
    if a0 != a1 {
        for i in 0..16 {
            let av = i32::from(pixels[i * 4 + 3]);
            let level = ((a0 - av) * 14 + span) / (2 * span);
            let idx = if level == 0 {
                0u64
            } else if level == 7 {
                1
            } else {
                (level + 1) as u64
            };
            a_bits |= idx << (3 * i);
        }
    }

    let high = if any_shown {
        [
            i32::from(high_u8[0]),
            i32::from(high_u8[1]),
            i32::from(high_u8[2]),
        ]
    } else {
        [0, 0, 0]
    };
    let low = if any_shown {
        [
            i32::from(low_u8[0]),
            i32::from(low_u8[1]),
            i32::from(low_u8[2]),
        ]
    } else {
        [0, 0, 0]
    };

    let mut c0 = to_565(high);
    let mut c1 = to_565(low);
    if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let e0 = from_565(c0);
    let e1 = from_565(c1);
    let axis = [e0[0] - e1[0], e0[1] - e1[1], e0[2] - e1[2]];
    let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).max(1);
    let mut c_bits: u32 = 0;
    if c0 != c1 {
        let mut dots = [0i32; 16];
        if !use_simd || !try_project_16(pixels, e1, axis, &mut dots) {
            for (i, slot) in dots.iter_mut().enumerate() {
                let off = i * 4;
                let b = i32::from(pixels[off]);
                let g = i32::from(pixels[off + 1]);
                let r = i32::from(pixels[off + 2]);
                *slot = (r - e1[0]) * axis[0] + (g - e1[1]) * axis[1] + (b - e1[2]) * axis[2];
            }
        }
        let denom = 2 * length;
        for (i, &along) in dots.iter().enumerate() {
            let step = ((along * 6 + length) / denom).clamp(0, 3);
            let idx: u32 = match step {
                0 => 1,
                1 => 3,
                2 => 2,
                _ => 0,
            };
            c_bits |= idx << (2 * i);
        }
    }

    let alpha_word = u64::from(a0_u8) | (u64::from(a1_u8) << 8) | (a_bits << 16);
    let color_word = u64::from(c0) | (u64::from(c1) << 16) | (u64::from(c_bits) << 32);
    out.extend_from_slice(&alpha_word.to_le_bytes());
    out.extend_from_slice(&color_word.to_le_bytes());
}

fn encode_block(bgra: &[u8], width: usize, bx: usize, by: usize, out: &mut Vec<u8>) {
    let pixels = gather_block(bgra, width, bx, by);
    encode_block_with(&pixels, true, out);
}

pub fn encode_dxt5(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let blocks_x = w / 4;
    let blocks_y = h / 4;
    let mut out = Vec::with_capacity(blocks_x * blocks_y * 16);
    for by in 0..blocks_y {
        for bx in 0..blocks_x {
            encode_block(bgra, w, bx, by, &mut out);
        }
    }
    out
}

pub fn bgra_tex_as_dxt5(tex: &[u8]) -> Option<Vec<u8>> {
    let info = tex_info(tex)?;
    let w = info.width;
    let h = info.height;
    if info.format != TEX_BGRA8 || info.has_mipmaps || w == 0 || h == 0 || w % 4 != 0 || h % 4 != 0
    {
        return None;
    }
    let body_len = (w as usize) * (h as usize) * 4;
    if tex.len() != TEX_HEADER + body_len {
        return None;
    }
    let mut out = tex[..TEX_HEADER].to_vec();
    out[9] = TEX_DXT5;
    out.extend_from_slice(&encode_dxt5(&tex[TEX_HEADER..], w, h));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bgra_tex(width: u16, height: u16, pixel: [u8; 4]) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(b"TEX\x00");
        t.extend_from_slice(&width.to_le_bytes());
        t.extend_from_slice(&height.to_le_bytes());
        t.push(0);
        t.push(TEX_BGRA8);
        t.push(0);
        t.push(0);
        for _ in 0..(width as usize * height as usize) {
            t.extend_from_slice(&pixel);
        }
        t
    }

    #[test]
    fn encode_output_size_is_one_dxt5_block_per_4x4() {
        let bgra = vec![0u8; 8 * 8 * 4];
        let out = encode_dxt5(&bgra, 8, 8);
        assert_eq!(out.len(), (8 / 4) * (8 / 4) * 16);
    }

    #[test]
    fn encode_larger_output_size() {
        let bgra = vec![127u8; 64 * 32 * 4];
        let out = encode_dxt5(&bgra, 64, 32);
        assert_eq!(out.len(), (64 / 4) * (32 / 4) * 16);
    }

    #[test]
    fn solid_opaque_block_round_trips_endpoints() {
        let bgra = {
            let mut v = Vec::new();
            for _ in 0..16 {
                v.extend_from_slice(&[0x20, 0x40, 0x80, 0xff]);
            }
            v
        };
        let out = encode_dxt5(&bgra, 4, 4);
        assert_eq!(out.len(), 16);
        assert_eq!(out[0], 0xff);
        assert_eq!(out[1], 0xff);
    }

    #[test]
    fn bgra_tex_without_mipmaps_becomes_dxt5() {
        let tex = bgra_tex(4, 4, [10, 20, 30, 255]);
        let out = bgra_tex_as_dxt5(&tex).expect("convertible");
        assert_eq!(out.len(), TEX_HEADER + 16);
        assert_eq!(out[9], TEX_DXT5);
        assert_eq!(&out[0..4], b"TEX\x00");
    }

    #[test]
    fn rejects_non_bgra_and_mipmapped() {
        let mut mip = bgra_tex(4, 4, [0, 0, 0, 0]);
        mip[11] = 1;
        assert!(bgra_tex_as_dxt5(&mip).is_none());
        let mut odd = bgra_tex(4, 4, [0, 0, 0, 0]);
        odd[9] = TEX_DXT5;
        assert!(bgra_tex_as_dxt5(&odd).is_none());
        assert!(bgra_tex_as_dxt5(b"not a tex").is_none());
    }

    #[test]
    fn rejects_dimensions_not_multiple_of_four() {
        let tex = bgra_tex(6, 4, [0, 0, 0, 0]);
        assert!(bgra_tex_as_dxt5(&tex).is_none());
    }

    #[test]
    fn avx2_dxt5_matches_scalar_bit_for_bit() {
        let mut bgra = vec![0u8; 64 * 32 * 4];
        for (idx, chunk) in bgra.chunks_exact_mut(4).enumerate() {
            let alpha = match idx % 7 {
                0 => 0,
                1 => 255,
                _ => ((idx * 37) & 0xff) as u8,
            };
            chunk[0] = ((idx * 53 + 11) & 0xff) as u8;
            chunk[1] = ((idx * 97 + 23) & 0xff) as u8;
            chunk[2] = ((idx * 19 + 41) & 0xff) as u8;
            chunk[3] = alpha;
        }
        let mut simd_out = Vec::new();
        let mut scalar_out = Vec::new();
        for by in 0..8 {
            for bx in 0..16 {
                let pixels = gather_block(&bgra, 64, bx, by);
                encode_block_with(&pixels, true, &mut simd_out);
                encode_block_with(&pixels, false, &mut scalar_out);
            }
        }
        assert_eq!(simd_out, scalar_out);

        let all_zero = [0u8; 64];
        let mut z_simd = Vec::new();
        let mut z_scalar = Vec::new();
        encode_block_with(&all_zero, true, &mut z_simd);
        encode_block_with(&all_zero, false, &mut z_scalar);
        assert_eq!(z_simd, z_scalar);
    }
}
