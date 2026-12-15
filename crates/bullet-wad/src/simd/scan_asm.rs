#![allow(unsafe_code)]

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_zero_avx2(ptr: *const u8, chunks: usize) -> usize {
    let found: usize;
    unsafe {
        core::arch::asm!(
            "vpxor ymm0, ymm0, ymm0",
            "xor {idx}, {idx}",
            "2:",
            "vpcmpeqb ymm1, ymm0, [{p} + {idx}]",
            "vpmovmskb {mask:e}, ymm1",
            "test {mask:e}, {mask:e}",
            "jnz 3f",
            "add {idx}, 32",
            "dec {n}",
            "jnz 2b",
            "jmp 4f",
            "3:",
            "bsf {mask:e}, {mask:e}",
            "add {idx}, {mask}",
            "4:",
            p = in(reg) ptr,
            n = inout(reg) chunks => _,
            idx = out(reg) found,
            mask = out(reg) _,
            out("ymm0") _,
            out("ymm1") _,
            options(nostack, readonly),
        );
    }
    found
}

#[must_use]
pub fn find_zero(data: &[u8]) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    let start = {
        let chunks = data.len() / 32;
        if chunks > 0 && std::arch::is_x86_feature_detected!("avx2") {
            let pos = unsafe { find_zero_avx2(data.as_ptr(), chunks) };
            let limit = chunks * 32;
            if pos < limit {
                return Some(pos);
            }
            limit
        } else {
            0
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let start = 0usize;
    data[start..]
        .iter()
        .position(|&b| b == 0)
        .map(|rel| start + rel)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_u64_masked_avx2(ptr: *const u8, chunks: usize, mask: u64, target: u64) -> usize {
    let found_bytes: usize;
    unsafe {
        core::arch::asm!(
            "vpbroadcastq ymm2, qword ptr [{m}]",
            "vpbroadcastq ymm3, qword ptr [{t}]",
            "xor {idx}, {idx}",
            "2:",
            "vmovdqu ymm0, [{p} + {idx}]",
            "vpand ymm0, ymm0, ymm2",
            "vpcmpeqq ymm0, ymm0, ymm3",
            "vmovmskpd {bits:e}, ymm0",
            "test {bits:e}, {bits:e}",
            "jnz 3f",
            "add {idx}, 32",
            "dec {n}",
            "jnz 2b",
            "jmp 4f",
            "3:",
            "bsf {bits:e}, {bits:e}",
            "shl {bits}, 3",
            "add {idx}, {bits}",
            "4:",
            p = in(reg) ptr,
            n = inout(reg) chunks => _,
            m = in(reg) core::ptr::addr_of!(mask),
            t = in(reg) core::ptr::addr_of!(target),
            idx = out(reg) found_bytes,
            bits = out(reg) _,
            out("ymm0") _,
            out("ymm2") _,
            out("ymm3") _,
            options(nostack, readonly),
        );
    }
    found_bytes / 8
}

#[must_use]
pub fn find_u64_masked(entries_le: &[u8], count: usize, mask: u64, target: u64) -> Option<usize> {
    let max_count = (entries_le.len() / 8).min(count);
    #[cfg(target_arch = "x86_64")]
    let start = {
        let chunks = max_count / 4;
        if chunks > 0 && std::arch::is_x86_feature_detected!("avx2") {
            let idx = unsafe { find_u64_masked_avx2(entries_le.as_ptr(), chunks, mask, target) };
            let limit = chunks * 4;
            if idx < limit {
                return Some(idx);
            }
            limit
        } else {
            0
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let start = 0usize;
    for i in start..max_count {
        let pos = i * 8;
        let v = u64::from_le_bytes([
            entries_le[pos],
            entries_le[pos + 1],
            entries_le[pos + 2],
            entries_le[pos + 3],
            entries_le[pos + 4],
            entries_le[pos + 5],
            entries_le[pos + 6],
            entries_le[pos + 7],
        ]);
        if (v & mask) == target {
            return Some(i);
        }
    }
    None
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_byte_pair_avx2(ptr: *const u8, chunks: usize, b0: u8, b1: u8) -> usize {
    let found: usize;
    unsafe {
        core::arch::asm!(
            "vpbroadcastb ymm2, byte ptr [{p0}]",
            "vpbroadcastb ymm3, byte ptr [{p1}]",
            "xor {idx}, {idx}",
            "2:",
            "vmovdqu ymm0, [{p} + {idx}]",
            "vmovdqu ymm1, [{p} + {idx} + 1]",
            "vpcmpeqb ymm0, ymm0, ymm2",
            "vpcmpeqb ymm1, ymm1, ymm3",
            "vpand ymm0, ymm0, ymm1",
            "vpmovmskb {mask:e}, ymm0",
            "test {mask:e}, {mask:e}",
            "jnz 3f",
            "add {idx}, 32",
            "dec {n}",
            "jnz 2b",
            "jmp 4f",
            "3:",
            "bsf {mask:e}, {mask:e}",
            "add {idx}, {mask}",
            "4:",
            p = in(reg) ptr,
            n = inout(reg) chunks => _,
            p0 = in(reg) core::ptr::addr_of!(b0),
            p1 = in(reg) core::ptr::addr_of!(b1),
            idx = out(reg) found,
            mask = out(reg) _,
            out("ymm0") _,
            out("ymm1") _,
            out("ymm2") _,
            out("ymm3") _,
            options(nostack, readonly),
        );
    }
    found
}

#[must_use]
pub fn find_byte_pair(data: &[u8], b0: u8, b1: u8) -> Option<usize> {
    if data.len() < 2 {
        return None;
    }
    #[cfg(target_arch = "x86_64")]
    let start = {
        let chunks = (data.len() - 1) / 32;
        if chunks > 0 && std::arch::is_x86_feature_detected!("avx2") {
            let pos = unsafe { find_byte_pair_avx2(data.as_ptr(), chunks, b0, b1) };
            let limit = chunks * 32;
            if pos < limit {
                return Some(pos);
            }
            limit
        } else {
            0
        }
    };
    #[cfg(not(target_arch = "x86_64"))]
    let start = 0usize;
    let limit = data.len() - 1;
    (start..limit).find(|&i| data[i] == b0 && data[i + 1] == b1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_zero_matches_scalar_at_every_position_and_tail() {
        for len in [0, 1, 15, 31, 32, 33, 63, 64, 65, 97] {
            let mut buf = vec![0x7Au8; len];
            assert_eq!(find_zero(&buf), None);
            for pos in 0..len {
                buf[pos] = 0;
                assert_eq!(find_zero(&buf), Some(pos), "len={len} pos={pos}");
                buf[pos] = 0x7A;
            }
        }
    }

    #[test]
    fn find_u64_masked_matches_scalar_across_lane_boundaries() {
        let mask = (1u64 << 38) - 1;
        for count in [0, 1, 3, 4, 5, 8, 11, 17] {
            let mut raw = Vec::with_capacity(count * 8);
            for i in 0..count {
                let entry = ((i as u64 + 100) & mask) | (((i as u64) * 7) << 38);
                raw.extend_from_slice(&entry.to_le_bytes());
            }
            assert_eq!(find_u64_masked(&raw, count, mask, 999_999), None);
            for i in 0..count {
                assert_eq!(
                    find_u64_masked(&raw, count, mask, (i as u64 + 100) & mask),
                    Some(i),
                    "count={count} i={i}"
                );
            }
        }
    }

    #[test]
    fn find_byte_pair_matches_scalar_including_32_byte_boundary() {
        for len in [0, 1, 2, 31, 32, 33, 34, 64, 65, 96] {
            let mut buf = vec![0x11u8; len];
            assert_eq!(find_byte_pair(&buf, 0x2A, 0x00), None);
            for pos in 0..len.saturating_sub(1) {
                buf[pos] = 0x2A;
                buf[pos + 1] = 0x00;
                assert_eq!(
                    find_byte_pair(&buf, 0x2A, 0x00),
                    Some(pos),
                    "len={len} pos={pos}"
                );
                buf[pos] = 0x11;
                buf[pos + 1] = 0x11;
            }
        }
    }
}
