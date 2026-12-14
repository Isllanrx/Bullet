#![allow(unsafe_code)]

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn lower_chunks_avx2(src: *const u8, dst: *mut u8, chunks: usize) {
    let lo_bound: [u8; 32] = [b'A' - 1; 32];
    let hi_bound: [u8; 32] = [b'Z'; 32];
    let diff: [u8; 32] = [0x20; 32];
    unsafe {
        core::arch::asm!(
            "vmovdqu ymm3, [{lo}]",
            "vmovdqu ymm4, [{hi}]",
            "vmovdqu ymm5, [{diff}]",
            "2:",
            "vmovdqu ymm0, [{s}]",
            "vpcmpgtb ymm1, ymm0, ymm3",
            "vpcmpgtb ymm2, ymm0, ymm4",
            "vpandn ymm1, ymm2, ymm1",
            "vpand ymm1, ymm1, ymm5",
            "vpaddb ymm0, ymm0, ymm1",
            "vmovdqu [{d}], ymm0",
            "add {s}, 32",
            "add {d}, 32",
            "dec {n}",
            "jnz 2b",
            s = inout(reg) src => _,
            d = inout(reg) dst => _,
            n = inout(reg) chunks => _,
            lo = in(reg) lo_bound.as_ptr(),
            hi = in(reg) hi_bound.as_ptr(),
            diff = in(reg) diff.as_ptr(),
            out("ymm0") _,
            out("ymm1") _,
            out("ymm2") _,
            out("ymm3") _,
            out("ymm4") _,
            out("ymm5") _,
            options(nostack),
        );
    }
}

pub fn lower_ascii_into(src: &[u8], dst: &mut [u8]) {
    let len = src.len().min(dst.len());
    #[cfg(target_arch = "x86_64")]
    let offset = {
        let chunks = len / 32;
        if chunks > 0 && std::arch::is_x86_feature_detected!("avx2") {
            unsafe { lower_chunks_avx2(src.as_ptr(), dst.as_mut_ptr(), chunks) };
            chunks * 32
        } else {
            0
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let offset = 0usize;
    for i in offset..len {
        dst[i] = src[i].to_ascii_lowercase();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avx2_ascii_lowercase_matches_std_for_all_bytes_and_lengths() {
        let all_bytes: Vec<u8> = (0u8..=255).collect();
        let mut out = vec![0u8; 256];
        lower_ascii_into(&all_bytes, &mut out);
        let expected: Vec<u8> = all_bytes.iter().map(u8::to_ascii_lowercase).collect();
        assert_eq!(out, expected);

        for len in [0, 1, 7, 15, 31, 32, 33, 63, 64, 65, 127, 128, 255] {
            let input = &all_bytes[..len];
            let mut got = vec![0u8; len];
            lower_ascii_into(input, &mut got);
            assert_eq!(got, expected[..len]);
        }
    }
}
