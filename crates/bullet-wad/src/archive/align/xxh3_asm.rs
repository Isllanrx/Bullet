#![allow(unsafe_code)]

#[cfg(any(target_arch = "x86_64", test))]
use super::SECRET;
#[cfg(target_arch = "x86_64")]
use super::xxh3::PRIME32_1;

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn acc_512_avx2(acc: &mut [u64; 8], data: &[u8], sec: &[u8]) {
    let acc_ptr = acc.as_mut_ptr();
    let data_ptr = data.as_ptr();
    let sec_ptr = sec.as_ptr();
    unsafe {
        core::arch::asm!(
            "vmovdqu ymm0, [{acc}]",
            "vmovdqu ymm1, [{acc} + 32]",
            "vmovdqu ymm2, [{data}]",
            "vmovdqu ymm3, [{sec}]",
            "vpxor ymm4, ymm2, ymm3",
            "vpshufd ymm5, ymm4, 0x31",
            "vpmuludq ymm4, ymm4, ymm5",
            "vpshufd ymm2, ymm2, 0x4E",
            "vpaddq ymm0, ymm0, ymm2",
            "vpaddq ymm0, ymm0, ymm4",
            "vmovdqu ymm2, [{data} + 32]",
            "vmovdqu ymm3, [{sec} + 32]",
            "vpxor ymm4, ymm2, ymm3",
            "vpshufd ymm5, ymm4, 0x31",
            "vpmuludq ymm4, ymm4, ymm5",
            "vpshufd ymm2, ymm2, 0x4E",
            "vpaddq ymm1, ymm1, ymm2",
            "vpaddq ymm1, ymm1, ymm4",
            "vmovdqu [{acc}], ymm0",
            "vmovdqu [{acc} + 32], ymm1",
            acc = in(reg) acc_ptr,
            data = in(reg) data_ptr,
            sec = in(reg) sec_ptr,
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
unsafe fn scramble_avx2(acc: &mut [u64; 8], sec: &[u8]) {
    let prime = PRIME32_1 as u32;
    let acc_ptr = acc.as_mut_ptr();
    let sec_ptr = sec.as_ptr();
    let prime_ptr = core::ptr::addr_of!(prime);
    unsafe {
        core::arch::asm!(
            "vpbroadcastd ymm5, dword ptr [{prime}]",
            "vmovdqu ymm0, [{acc}]",
            "vpsrlq ymm2, ymm0, 47",
            "vpxor ymm0, ymm0, ymm2",
            "vmovdqu ymm3, [{sec}]",
            "vpxor ymm0, ymm0, ymm3",
            "vpsrlq ymm2, ymm0, 32",
            "vpmuludq ymm0, ymm0, ymm5",
            "vpmuludq ymm2, ymm2, ymm5",
            "vpsllq ymm2, ymm2, 32",
            "vpaddq ymm0, ymm0, ymm2",
            "vmovdqu [{acc}], ymm0",
            "vmovdqu ymm1, [{acc} + 32]",
            "vpsrlq ymm2, ymm1, 47",
            "vpxor ymm1, ymm1, ymm2",
            "vmovdqu ymm3, [{sec} + 32]",
            "vpxor ymm1, ymm1, ymm3",
            "vpsrlq ymm2, ymm1, 32",
            "vpmuludq ymm1, ymm1, ymm5",
            "vpmuludq ymm2, ymm2, ymm5",
            "vpsllq ymm2, ymm2, 32",
            "vpaddq ymm1, ymm1, ymm2",
            "vmovdqu [{acc} + 32], ymm1",
            acc = in(reg) acc_ptr,
            sec = in(reg) sec_ptr,
            prime = in(reg) prime_ptr,
            out("ymm0") _,
            out("ymm1") _,
            out("ymm2") _,
            out("ymm3") _,
            out("ymm5") _,
            options(nostack),
        );
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn accumulate_blocks_avx2(acc: &mut [u64; 8], buf: &[u8], first: usize, last: usize) {
    let prime = PRIME32_1 as u32;
    let prime_ptr = core::ptr::addr_of!(prime);
    let blk_ptr = unsafe { buf.as_ptr().add(first * 1024) };
    let blocks = last - first;
    let sec_base = SECRET.as_ptr();
    let acc_ptr = acc.as_mut_ptr();
    unsafe {
        core::arch::asm!(
            "vmovdqu ymm0, [{acc}]",
            "vmovdqu ymm1, [{acc} + 32]",
            "2:",
            "mov {sec}, {sec_base}",
            "mov {s}, 16",
            "3:",
            "vmovdqu ymm2, [{blk}]",
            "vmovdqu ymm3, [{sec}]",
            "vpxor ymm4, ymm2, ymm3",
            "vpshufd ymm5, ymm4, 0x31",
            "vpmuludq ymm4, ymm4, ymm5",
            "vpshufd ymm2, ymm2, 0x4E",
            "vpaddq ymm0, ymm0, ymm2",
            "vpaddq ymm0, ymm0, ymm4",
            "vmovdqu ymm2, [{blk} + 32]",
            "vmovdqu ymm3, [{sec} + 32]",
            "vpxor ymm4, ymm2, ymm3",
            "vpshufd ymm5, ymm4, 0x31",
            "vpmuludq ymm4, ymm4, ymm5",
            "vpshufd ymm2, ymm2, 0x4E",
            "vpaddq ymm1, ymm1, ymm2",
            "vpaddq ymm1, ymm1, ymm4",
            "add {blk}, 64",
            "add {sec}, 8",
            "dec {s}",
            "jnz 3b",
            "vpbroadcastd ymm5, dword ptr [{prime}]",
            "vpsrlq ymm2, ymm0, 47",
            "vpxor ymm0, ymm0, ymm2",
            "vmovdqu ymm3, [{sec_base} + 128]",
            "vpxor ymm0, ymm0, ymm3",
            "vpsrlq ymm2, ymm0, 32",
            "vpmuludq ymm0, ymm0, ymm5",
            "vpmuludq ymm2, ymm2, ymm5",
            "vpsllq ymm2, ymm2, 32",
            "vpaddq ymm0, ymm0, ymm2",
            "vpsrlq ymm2, ymm1, 47",
            "vpxor ymm1, ymm1, ymm2",
            "vmovdqu ymm3, [{sec_base} + 160]",
            "vpxor ymm1, ymm1, ymm3",
            "vpsrlq ymm2, ymm1, 32",
            "vpmuludq ymm1, ymm1, ymm5",
            "vpmuludq ymm2, ymm2, ymm5",
            "vpsllq ymm2, ymm2, 32",
            "vpaddq ymm1, ymm1, ymm2",
            "dec {blocks}",
            "jnz 2b",
            "vmovdqu [{acc}], ymm0",
            "vmovdqu [{acc} + 32], ymm1",
            acc = in(reg) acc_ptr,
            blk = inout(reg) blk_ptr => _,
            blocks = inout(reg) blocks => _,
            sec_base = in(reg) sec_base,
            prime = in(reg) prime_ptr,
            sec = out(reg) _,
            s = out(reg) _,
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

#[cfg_attr(not(target_arch = "x86_64"), allow(unused_variables))]
pub fn try_acc_512_full(acc: &mut [u64; 8], data: &[u8], sec: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        if data.len() >= 64 && sec.len() >= 64 && std::arch::is_x86_feature_detected!("avx2") {
            unsafe { acc_512_avx2(acc, data, sec) };
            return true;
        }
    }
    false
}

#[cfg_attr(not(target_arch = "x86_64"), allow(unused_variables))]
pub fn try_scramble(acc: &mut [u64; 8], sec: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        if sec.len() >= 64 && std::arch::is_x86_feature_detected!("avx2") {
            unsafe { scramble_avx2(acc, sec) };
            return true;
        }
    }
    false
}

#[cfg_attr(not(target_arch = "x86_64"), allow(unused_variables))]
pub fn try_accumulate_blocks(acc: &mut [u64; 8], buf: &[u8], first: usize, last: usize) -> bool {
    if first >= last {
        return true;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if let Some(end) = last.checked_mul(1024)
            && end <= buf.len()
            && std::arch::is_x86_feature_detected!("avx2")
        {
            unsafe { accumulate_blocks_avx2(acc, buf, first, last) };
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::align::xxh3::{
        acc_512_scalar, acc_init, accumulate_blocks_scalar, scramble_scalar,
    };

    #[test]
    fn avx2_acc_512_matches_scalar_bit_for_bit() {
        let mut a_asm = acc_init();
        let mut a_ref = acc_init();
        let data: Vec<u8> = (0u8..128)
            .map(|i| i.wrapping_mul(73).wrapping_add(19))
            .collect();
        for s in 0..8 {
            let off = s * 8;
            if try_acc_512_full(&mut a_asm, &data[off..off + 64], &SECRET[off..off + 64]) {
                acc_512_scalar(&mut a_ref, &data[off..off + 64], &SECRET[off..off + 64], 0);
                assert_eq!(a_asm, a_ref);
            }
        }
    }

    #[test]
    fn avx2_scramble_and_blocks_match_scalar_bit_for_bit() {
        let mut buf = vec![0u8; 64 * 1024];
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (i.wrapping_mul(131) ^ (i >> 3)) as u8;
        }
        let mut a_asm = acc_init();
        let mut a_ref = acc_init();
        if try_accumulate_blocks(&mut a_asm, &buf, 0, 64) {
            accumulate_blocks_scalar(&mut a_ref, &buf, 0, 64);
            assert_eq!(a_asm, a_ref);
        }
        let mut s_asm = a_asm;
        let mut s_ref = a_ref;
        if try_scramble(&mut s_asm, &SECRET[128..192]) {
            scramble_scalar(&mut s_ref, &SECRET[128..192]);
            assert_eq!(s_asm, s_ref);
        }
    }

    #[test]
    #[ignore]
    fn bench_asm_vs_scalar_hotpaths() {
        use std::hint::black_box;
        use std::time::Instant;

        let buf = vec![0x5Au8; 64 * 1024 * 1024];
        let mut a1 = acc_init();
        let t0 = Instant::now();
        accumulate_blocks_scalar(&mut a1, black_box(&buf), 0, 64 * 1024);
        let d_xxh_scalar = t0.elapsed();

        let mut a2 = acc_init();
        let t1 = Instant::now();
        assert!(try_accumulate_blocks(
            &mut a2,
            black_box(&buf),
            0,
            64 * 1024
        ));
        let d_xxh_asm = t1.elapsed();
        assert_eq!(a1, a2);

        let path = "ASSETS/Characters/Viego/Skins/Skin43/Animations/Viego_Skin43_Attack1.anm";
        let t2 = Instant::now();
        let mut h_old = 0u64;
        for _ in 0..300_000 {
            let low = black_box(path).to_ascii_lowercase();
            h_old ^= xxhash_rust::xxh64::xxh64(low.as_bytes(), 0);
        }
        let d_hash_scalar = t2.elapsed();

        let t3 = Instant::now();
        let mut h_new = 0u64;
        for _ in 0..300_000 {
            h_new ^= crate::hash::wad_path_hash(black_box(path));
        }
        let d_hash_asm = t3.elapsed();
        assert_eq!(h_old, h_new);

        let mut bgra = vec![0u8; 512 * 512 * 4];
        for (i, b) in bgra.iter_mut().enumerate() {
            *b = (i.wrapping_mul(73) ^ (i >> 2)) as u8;
        }
        let t4 = Instant::now();
        let dxt_new = crate::encode_dxt5(black_box(&bgra), 512, 512);
        let d_dxt_asm = t4.elapsed();
        assert_eq!(dxt_new.len(), (512 / 4) * (512 / 4) * 16);

        println!(
            "BENCH xxh3_64MiB: scalar={:.2}ms asm={:.2}ms speedup={:.2}x",
            d_xxh_scalar.as_secs_f64() * 1000.0,
            d_xxh_asm.as_secs_f64() * 1000.0,
            d_xxh_scalar.as_secs_f64() / d_xxh_asm.as_secs_f64()
        );
        println!(
            "BENCH wad_path_hash_300k: scalar_alloc={:.2}ms asm_stack={:.2}ms speedup={:.2}x",
            d_hash_scalar.as_secs_f64() * 1000.0,
            d_hash_asm.as_secs_f64() * 1000.0,
            d_hash_scalar.as_secs_f64() / d_hash_asm.as_secs_f64()
        );
        println!(
            "BENCH dxt5_512x512: asm={:.2}ms",
            d_dxt_asm.as_secs_f64() * 1000.0
        );
    }
}
