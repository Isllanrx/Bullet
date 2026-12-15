pub mod pixel_asm;
pub mod scan_asm;

pub use pixel_asm::downsample_bgra_2x;
pub use scan_asm::{find_byte_pair, find_u64_masked, find_zero};

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;
    use std::time::Instant;

    #[test]
    #[ignore = "microbenchmark: run with --release -- --ignored --nocapture"]
    fn bench_simd_kernels_vs_scalar() {
        let mut text = vec![b'A'; 20 * 1024 * 1024];
        for pos in (110..text.len()).step_by(111) {
            text[pos] = 0;
        }
        let t0 = Instant::now();
        let mut acc_scalar = 0usize;
        for _ in 0..3 {
            let mut off = 0;
            while off < text.len() {
                let rel = text[off..].iter().position(|&b| b == 0).unwrap_or(0);
                acc_scalar = acc_scalar.wrapping_add(rel);
                off += rel + 1;
            }
        }
        let s_zero = t0.elapsed();
        let t1 = Instant::now();
        let mut acc_simd = 0usize;
        for _ in 0..3 {
            let mut off = 0;
            while off < text.len() {
                let rel = find_zero(&text[off..]).unwrap_or(0);
                acc_simd = acc_simd.wrapping_add(rel);
                off += rel + 1;
            }
        }
        let v_zero = t1.elapsed();
        assert_eq!(acc_scalar, acc_simd);

        let mask = (1u64 << 38) - 1;
        let count = 180_000usize;
        let mut entries = Vec::with_capacity(count * 8);
        for i in 0..count {
            let e = ((i as u64 + 1) & mask) | (((i as u64) * 3) << 38);
            entries.extend_from_slice(&e.to_le_bytes());
        }
        let target = 179_999u64 & mask;
        let t2 = Instant::now();
        let mut idx_s = 0usize;
        for _ in 0..500 {
            for i in 0..count {
                let p = i * 8;
                let v = u64::from_le_bytes([
                    entries[p],
                    entries[p + 1],
                    entries[p + 2],
                    entries[p + 3],
                    entries[p + 4],
                    entries[p + 5],
                    entries[p + 6],
                    entries[p + 7],
                ]);
                if (v & mask) == target {
                    idx_s = black_box(i);
                    break;
                }
            }
        }
        let s_u64 = t2.elapsed();
        let t3 = Instant::now();
        let mut idx_v = 0usize;
        for _ in 0..500 {
            idx_v = black_box(find_u64_masked(&entries, count, mask, target).unwrap_or(0));
        }
        let v_u64 = t3.elapsed();
        assert_eq!(idx_s, idx_v);

        let mut bin = vec![0x42u8; 3 * 1024 * 1024];
        let last = bin.len() - 4;
        bin[last] = 0x20;
        bin[last + 1] = 0x00;
        let t4 = Instant::now();
        let mut p_s = 0usize;
        for _ in 0..200 {
            for i in 0..bin.len() - 1 {
                if bin[i] == 0x20 && bin[i + 1] == 0x00 {
                    p_s = black_box(i);
                    break;
                }
            }
        }
        let s_pair = t4.elapsed();
        let t5 = Instant::now();
        let mut p_v = 0usize;
        for _ in 0..200 {
            p_v = black_box(find_byte_pair(&bin, 0x20, 0x00).unwrap_or(0));
        }
        let v_pair = t5.elapsed();
        assert_eq!(p_s, p_v);

        let img = vec![0xA5u8; 2048 * 2048 * 4];
        let t6 = Instant::now();
        let mut ds_len = 0usize;
        for _ in 0..20 {
            let out = downsample_bgra_2x(black_box(&img), 2048, 2048).expect("ds");
            ds_len = black_box(out.len());
        }
        let v_ds = t6.elapsed();
        assert_eq!(ds_len, 1024 * 1024 * 4);

        println!(
            "find_zero (3x20MB): scalar={:.2}ms avx2={:.2}ms ({:.2}x)",
            s_zero.as_secs_f64() * 1e3,
            v_zero.as_secs_f64() * 1e3,
            s_zero.as_secs_f64() / v_zero.as_secs_f64()
        );
        println!(
            "find_u64_masked (500x180k): scalar={:.2}ms avx2={:.2}ms ({:.2}x)",
            s_u64.as_secs_f64() * 1e3,
            v_u64.as_secs_f64() * 1e3,
            s_u64.as_secs_f64() / v_u64.as_secs_f64()
        );
        println!(
            "find_byte_pair (200x3MB): scalar={:.2}ms avx2={:.2}ms ({:.2}x)",
            s_pair.as_secs_f64() * 1e3,
            v_pair.as_secs_f64() * 1e3,
            s_pair.as_secs_f64() / v_pair.as_secs_f64()
        );
        println!(
            "downsample_bgra_2x (20x2048^2): avx2={:.2}ms ({:.2}ms/tex)",
            v_ds.as_secs_f64() * 1e3,
            v_ds.as_secs_f64() * 1e3 / 20.0
        );
    }
}
