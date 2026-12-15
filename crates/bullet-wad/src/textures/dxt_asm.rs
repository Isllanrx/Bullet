#![allow(unsafe_code)]

#[derive(Clone, Copy)]
pub struct BlockBounds {
    pub a0: u8,
    pub a1: u8,
    pub high: [u8; 3],
    pub low: [u8; 3],
    pub any_shown: bool,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn project_16_avx2(pixels: &[u8; 64], e1: [i32; 3], axis: [i32; 3], out: &mut [i32; 16]) {
    let e1_b = e1[2];
    let e1_g = e1[1];
    let e1_r = e1[0];
    let ax_b = axis[2];
    let ax_g = axis[1];
    let ax_r = axis[0];
    let mask_ff: u32 = 0x0000_00FF;
    let px_ptr = pixels.as_ptr();
    let out_ptr = out.as_mut_ptr();
    unsafe {
        core::arch::asm!(
            "vpbroadcastd ymm5, dword ptr [{mff}]",
            "vmovdqu ymm0, [{px}]",
            "vpand ymm1, ymm0, ymm5",
            "vpbroadcastd ymm4, dword ptr [{e1b}]",
            "vpsubd ymm1, ymm1, ymm4",
            "vpbroadcastd ymm4, dword ptr [{axb}]",
            "vpmulld ymm1, ymm1, ymm4",
            "vpsrld ymm2, ymm0, 8",
            "vpand ymm2, ymm2, ymm5",
            "vpbroadcastd ymm4, dword ptr [{e1g}]",
            "vpsubd ymm2, ymm2, ymm4",
            "vpbroadcastd ymm4, dword ptr [{axg}]",
            "vpmulld ymm2, ymm2, ymm4",
            "vpaddd ymm1, ymm1, ymm2",
            "vpsrld ymm3, ymm0, 16",
            "vpand ymm3, ymm3, ymm5",
            "vpbroadcastd ymm4, dword ptr [{e1r}]",
            "vpsubd ymm3, ymm3, ymm4",
            "vpbroadcastd ymm4, dword ptr [{axr}]",
            "vpmulld ymm3, ymm3, ymm4",
            "vpaddd ymm1, ymm1, ymm3",
            "vmovdqu [{out}], ymm1",
            "vmovdqu ymm0, [{px} + 32]",
            "vpand ymm1, ymm0, ymm5",
            "vpbroadcastd ymm4, dword ptr [{e1b}]",
            "vpsubd ymm1, ymm1, ymm4",
            "vpbroadcastd ymm4, dword ptr [{axb}]",
            "vpmulld ymm1, ymm1, ymm4",
            "vpsrld ymm2, ymm0, 8",
            "vpand ymm2, ymm2, ymm5",
            "vpbroadcastd ymm4, dword ptr [{e1g}]",
            "vpsubd ymm2, ymm2, ymm4",
            "vpbroadcastd ymm4, dword ptr [{axg}]",
            "vpmulld ymm2, ymm2, ymm4",
            "vpaddd ymm1, ymm1, ymm2",
            "vpsrld ymm3, ymm0, 16",
            "vpand ymm3, ymm3, ymm5",
            "vpbroadcastd ymm4, dword ptr [{e1r}]",
            "vpsubd ymm3, ymm3, ymm4",
            "vpbroadcastd ymm4, dword ptr [{axr}]",
            "vpmulld ymm3, ymm3, ymm4",
            "vpaddd ymm1, ymm1, ymm3",
            "vmovdqu [{out} + 32], ymm1",
            px = in(reg) px_ptr,
            out = in(reg) out_ptr,
            mff = in(reg) core::ptr::addr_of!(mask_ff),
            e1b = in(reg) core::ptr::addr_of!(e1_b),
            e1g = in(reg) core::ptr::addr_of!(e1_g),
            e1r = in(reg) core::ptr::addr_of!(e1_r),
            axb = in(reg) core::ptr::addr_of!(ax_b),
            axg = in(reg) core::ptr::addr_of!(ax_g),
            axr = in(reg) core::ptr::addr_of!(ax_r),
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn block_bounds_avx2(pixels: &[u8; 64]) -> BlockBounds {
    let mut reduced_max = [0u8; 16];
    let mut reduced_min = [0u8; 16];
    let mut alpha_max = [0u8; 16];
    let mut alpha_min = [0u8; 16];
    let alpha_mask: u32 = 0xFF00_0000;
    let rgb_ff: u32 = 0x00FF_FFFF;
    unsafe {
        core::arch::asm!(
            "vmovdqu ymm0, [{px}]",
            "vmovdqu ymm1, [{px} + 32]",
            "vpmaxub ymm2, ymm0, ymm1",
            "vpminub ymm3, ymm0, ymm1",
            "vextracti128 xmm4, ymm2, 1",
            "vpmaxub xmm2, xmm2, xmm4",
            "vmovdqu [{amax}], xmm2",
            "vextracti128 xmm4, ymm3, 1",
            "vpminub xmm3, xmm3, xmm4",
            "vmovdqu [{amin}], xmm3",
            "vpbroadcastd ymm5, dword ptr [{amask}]",
            "vpxor ymm4, ymm4, ymm4",
            "vpand ymm2, ymm0, ymm5",
            "vpcmpeqd ymm2, ymm2, ymm4",
            "vpand ymm3, ymm1, ymm5",
            "vpcmpeqd ymm3, ymm3, ymm4",
            "vpandn ymm4, ymm2, ymm0",
            "vpandn ymm5, ymm3, ymm1",
            "vpmaxub ymm4, ymm4, ymm5",
            "vextracti128 xmm5, ymm4, 1",
            "vpmaxub xmm4, xmm4, xmm5",
            "vmovdqu [{rmax}], xmm4",
            "vpbroadcastd ymm5, dword ptr [{rgbff}]",
            "vpand ymm2, ymm2, ymm5",
            "vpor ymm0, ymm0, ymm2",
            "vpand ymm3, ymm3, ymm5",
            "vpor ymm1, ymm1, ymm3",
            "vpminub ymm0, ymm0, ymm1",
            "vextracti128 xmm1, ymm0, 1",
            "vpminub xmm0, xmm0, xmm1",
            "vmovdqu [{rmin}], xmm0",
            px = in(reg) pixels.as_ptr(),
            amax = in(reg) alpha_max.as_mut_ptr(),
            amin = in(reg) alpha_min.as_mut_ptr(),
            rmax = in(reg) reduced_max.as_mut_ptr(),
            rmin = in(reg) reduced_min.as_mut_ptr(),
            amask = in(reg) core::ptr::addr_of!(alpha_mask),
            rgbff = in(reg) core::ptr::addr_of!(rgb_ff),
            out("ymm0") _,
            out("ymm1") _,
            out("ymm2") _,
            out("ymm3") _,
            out("ymm4") _,
            out("ymm5") _,
            options(nostack),
        );
    }
    let a0 = alpha_max[3]
        .max(alpha_max[7])
        .max(alpha_max[11])
        .max(alpha_max[15]);
    let a1 = alpha_min[3]
        .min(alpha_min[7])
        .min(alpha_min[11])
        .min(alpha_min[15]);
    if a0 == 0 {
        return BlockBounds {
            a0: 0,
            a1: 0,
            high: [0, 0, 0],
            low: [0, 0, 0],
            any_shown: false,
        };
    }
    let max_b = reduced_max[0]
        .max(reduced_max[4])
        .max(reduced_max[8])
        .max(reduced_max[12]);
    let max_g = reduced_max[1]
        .max(reduced_max[5])
        .max(reduced_max[9])
        .max(reduced_max[13]);
    let max_r = reduced_max[2]
        .max(reduced_max[6])
        .max(reduced_max[10])
        .max(reduced_max[14]);
    let min_b = reduced_min[0]
        .min(reduced_min[4])
        .min(reduced_min[8])
        .min(reduced_min[12]);
    let min_g = reduced_min[1]
        .min(reduced_min[5])
        .min(reduced_min[9])
        .min(reduced_min[13]);
    let min_r = reduced_min[2]
        .min(reduced_min[6])
        .min(reduced_min[10])
        .min(reduced_min[14]);
    BlockBounds {
        a0,
        a1,
        high: [max_r, max_g, max_b],
        low: [min_r, min_g, min_b],
        any_shown: true,
    }
}

#[cfg_attr(not(target_arch = "x86_64"), allow(unused_variables))]
pub fn try_block_bounds(pixels: &[u8; 64]) -> Option<BlockBounds> {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return Some(unsafe { block_bounds_avx2(pixels) });
        }
    }
    None
}

#[cfg_attr(not(target_arch = "x86_64"), allow(unused_variables))]
pub fn try_project_16(
    pixels: &[u8; 64],
    e1: [i32; 3],
    axis: [i32; 3],
    out: &mut [i32; 16],
) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            unsafe { project_16_avx2(pixels, e1, axis, out) };
            return true;
        }
    }
    false
}
