#![allow(unsafe_code)]

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn downsample_row_avx2(row0: *const u8, row1: *const u8, dst: *mut u8, pairs: usize) {
    unsafe {
        core::arch::asm!(
            "2:",
            "vpmovzxbw ymm0, xmmword ptr [{r0}]",
            "vpmovzxbw ymm1, xmmword ptr [{r1}]",
            "vpaddw ymm0, ymm0, ymm1",
            "vpsrldq ymm1, ymm0, 8",
            "vpaddw ymm0, ymm0, ymm1",
            "vpsrlw ymm0, ymm0, 2",
            "vpackuswb ymm0, ymm0, ymm0",
            "vmovd dword ptr [{d}], xmm0",
            "vextracti128 xmm1, ymm0, 1",
            "vmovd dword ptr [{d} + 4], xmm1",
            "add {r0}, 16",
            "add {r1}, 16",
            "add {d}, 8",
            "dec {n}",
            "jnz 2b",
            r0 = inout(reg) row0 => _,
            r1 = inout(reg) row1 => _,
            d = inout(reg) dst => _,
            n = inout(reg) pairs => _,
            out("ymm0") _,
            out("ymm1") _,
            options(nostack),
        );
    }
}

fn downsample_row_scalar(row0: &[u8], row1: &[u8], dst: &mut [u8], start_x: usize, out_w: usize) {
    for x in start_x..out_w {
        let sx = x * 8;
        let dx = x * 4;
        for c in 0..4 {
            let sum = u16::from(row0[sx + c])
                + u16::from(row0[sx + 4 + c])
                + u16::from(row1[sx + c])
                + u16::from(row1[sx + 4 + c]);
            dst[dx + c] = (sum >> 2) as u8;
        }
    }
}

#[must_use]
pub fn downsample_bgra_2x(src: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    if width < 2 || height < 2 {
        return None;
    }
    let row_bytes = width.checked_mul(4)?;
    let expected = row_bytes.checked_mul(height)?;
    if src.len() < expected {
        return None;
    }
    let out_w = width / 2;
    let out_h = height / 2;
    let out_row_bytes = out_w.checked_mul(4)?;
    let mut out = vec![0u8; out_row_bytes.checked_mul(out_h)?];

    #[cfg(target_arch = "x86_64")]
    let use_avx2 = out_w >= 2 && std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let use_avx2 = false;

    let simd_pairs = if use_avx2 { out_w / 2 } else { 0 };
    let tail_start = simd_pairs * 2;

    for y in 0..out_h {
        let r0_off = (y * 2) * row_bytes;
        let r1_off = (y * 2 + 1) * row_bytes;
        let dst_off = y * out_row_bytes;
        let row0 = &src[r0_off..r0_off + row_bytes];
        let row1 = &src[r1_off..r1_off + row_bytes];
        let dst = &mut out[dst_off..dst_off + out_row_bytes];

        #[cfg(target_arch = "x86_64")]
        if simd_pairs > 0 {
            unsafe {
                downsample_row_avx2(row0.as_ptr(), row1.as_ptr(), dst.as_mut_ptr(), simd_pairs);
            }
        }
        if tail_start < out_w {
            downsample_row_scalar(row0, row1, dst, tail_start, out_w);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scalar_reference(src: &[u8], width: usize, height: usize) -> Vec<u8> {
        let out_w = width / 2;
        let out_h = height / 2;
        let mut out = vec![0u8; out_w * out_h * 4];
        for y in 0..out_h {
            let r0 = &src[(y * 2) * width * 4..(y * 2 + 1) * width * 4];
            let r1 = &src[(y * 2 + 1) * width * 4..(y * 2 + 2) * width * 4];
            let dst = &mut out[y * out_w * 4..(y + 1) * out_w * 4];
            downsample_row_scalar(r0, r1, dst, 0, out_w);
        }
        out
    }

    #[test]
    fn avx2_downsample_bgra_2x_is_bit_exact_with_scalar() {
        for (w, h) in [(2, 2), (4, 4), (6, 4), (10, 6), (64, 64), (130, 66)] {
            let mut src = Vec::with_capacity(w * h * 4);
            let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ (w as u64 * 31 + h as u64);
            for _ in 0..(w * h * 4) {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                src.push((state >> 56) as u8);
            }
            let got = downsample_bgra_2x(&src, w, h).expect("downsample");
            let want = scalar_reference(&src, w, h);
            assert_eq!(got, want, "mismatch on {w}x{h}");
        }
    }

    #[test]
    fn rejects_invalid_dimensions_and_truncated_input() {
        assert!(downsample_bgra_2x(&[0u8; 4], 1, 2).is_none());
        assert!(downsample_bgra_2x(&[0u8; 4], 2, 1).is_none());
        assert!(downsample_bgra_2x(&[0u8; 8], 4, 4).is_none());
    }
}
