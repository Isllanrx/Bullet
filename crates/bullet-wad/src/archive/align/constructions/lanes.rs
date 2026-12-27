use super::super::SECRET;
use super::super::xxh3::{
    PRIME64_1, acc_512, accumulate_blocks, inv_avalanche, le64, mul128_fold64, put_le64,
};

pub(super) fn solve_last32(
    acc: &mut [u64; 8],
    buf: &mut [u8],
    total_len: usize,
    target_hash: u64,
    nb_blocks: usize,
    last_start: usize,
) {
    accumulate_blocks(acc, buf, 0, nb_blocks);

    let nb_stripes = ((total_len - 1) - last_start) / 64;
    for s in 0..nb_stripes {
        acc_512(acc, &buf[last_start + s * 64..], &SECRET[s * 8..], 0);
    }

    let off = total_len - 64;
    let sec = &SECRET[121..185];
    lower_lanes(acc, &buf[off..], sec);
    solve_upper_lanes(acc, buf, off, sec, total_len, target_hash);
}

pub(super) fn solve_mid32(
    acc: &mut [u64; 8],
    buf: &mut [u8],
    total_len: usize,
    target_hash: u64,
    nb_blocks: usize,
    last_start: usize,
    window: usize,
) {
    accumulate_blocks(acc, buf, 0, nb_blocks);

    let stripe = (window - 32 - last_start) / 64;
    let nb_stripes = ((total_len - 1) - last_start) / 64;
    for s in 0..nb_stripes {
        let data = &buf[last_start + s * 64..];
        if s == stripe {
            lower_lanes(acc, data, &SECRET[s * 8..]);
        } else {
            acc_512(acc, data, &SECRET[s * 8..], 0);
        }
    }
    acc_512(acc, &buf[total_len - 64..], &SECRET[121..185], 0);
    solve_upper_lanes(
        acc,
        buf,
        window - 32,
        &SECRET[stripe * 8..],
        total_len,
        target_hash,
    );
}

fn lower_lanes(acc: &mut [u64; 8], data: &[u8], sec: &[u8]) {
    for i in 0..4 {
        let dv = le64(data, i * 8);
        let sk = le64(sec, i * 8);
        let dk = dv ^ sk;
        acc[i ^ 1] = acc[i ^ 1].wrapping_add(dv);
        acc[i] = acc[i].wrapping_add((dk & 0xFFFF_FFFF).wrapping_mul(dk >> 32));
    }
}

fn solve_upper_lanes(
    acc: &[u64; 8],
    buf: &mut [u8],
    off: usize,
    sec: &[u8],
    total_len: usize,
    target_hash: u64,
) {
    let k0 = le64(SECRET, 11);
    let k1 = le64(SECRET, 19);
    let k2 = le64(SECRET, 27);
    let k3 = le64(SECRET, 35);
    let k4 = le64(SECRET, 43);
    let k5 = le64(SECRET, 51);
    let k6 = le64(SECRET, 59);
    let k7 = le64(SECRET, 67);
    let head_mix = mul128_fold64(acc[0] ^ k0, acc[1] ^ k1)
        .wrapping_add(mul128_fold64(acc[2] ^ k2, acc[3] ^ k3));
    let want_sum =
        inv_avalanche(target_hash).wrapping_sub((total_len as u64).wrapping_mul(PRIME64_1));
    let want_45_67 = want_sum.wrapping_sub(head_mix);

    let sk4 = le64(sec, 32);
    let sk5 = le64(sec, 40);
    let sk6 = le64(sec, 48);
    let sk7 = le64(sec, 56);
    let dv4 = (1u64 ^ k5).wrapping_sub(acc[5]);
    let dv6 = ((1u64 << 32) ^ k7).wrapping_sub(acc[7]);

    let d4 = dv4 ^ sk4;
    let d6 = dv6 ^ sk6;
    let sk5_lo = sk5 & 0xFFFF_FFFF;
    let sk7_lo = sk7 & 0xFFFF_FFFF;
    let acc4_base = acc[4]
        .wrapping_add(sk5_lo)
        .wrapping_add((d4 & 0xFFFF_FFFF).wrapping_mul(d4 >> 32));
    let acc6_base = acc[6]
        .wrapping_add(sk7_lo)
        .wrapping_add((d6 & 0xFFFF_FFFF).wrapping_mul(d6 >> 32));

    let x6_lo = (acc6_base ^ k6) & 0xFFFF_FFFF;
    let m45_lo = (acc4_base ^ k4) & 0xFFFF_FFFF;
    let want_m67_lo = want_45_67.wrapping_sub(m45_lo) & 0xFFFF_FFFF;
    let dv7_hi = (want_m67_lo ^ (k6 >> 32)).wrapping_sub(acc6_base >> 32) & 0xFFFF_FFFF;
    let mix67 = (x6_lo << 32) | want_m67_lo;

    let want_m45 = want_45_67.wrapping_sub(mix67);
    let want_acc4_hi = (want_m45 ^ k4) >> 32;
    let dv5_hi = want_acc4_hi.wrapping_sub(acc4_base >> 32) & 0xFFFF_FFFF;

    let dv5 = (dv5_hi << 32) | sk5_lo;
    let dv7 = (dv7_hi << 32) | sk7_lo;
    put_le64(buf, off + 32, dv4);
    put_le64(buf, off + 40, dv5);
    put_le64(buf, off + 48, dv6);
    put_le64(buf, off + 56, dv7);
}
