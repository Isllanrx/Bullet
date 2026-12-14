use super::*;
use xxhash_rust::xxh3::xxh3_64;

fn sample_bank(stem: &str, extra_hirc_action: bool) -> Vec<u8> {
    let bank_id = wwise_hash(stem);
    let mut out = Vec::new();
    out.extend_from_slice(b"BKHD");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&145u32.to_le_bytes());
    out.extend_from_slice(&bank_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    if extra_hirc_action {
        let mut body = Vec::new();
        body.extend_from_slice(&0x1122_3344u32.to_le_bytes());
        body.extend_from_slice(&[0x03, 0x04]);
        body.extend_from_slice(&[0u8; 4]);
        body.extend_from_slice(&bank_id.to_le_bytes());
        body.extend_from_slice(&0u32.to_le_bytes());
        let mut hirc = Vec::new();
        hirc.extend_from_slice(&1u32.to_le_bytes());
        hirc.push(3);
        hirc.extend_from_slice(&(body.len() as u32).to_le_bytes());
        hirc.extend_from_slice(&body);
        out.extend_from_slice(b"HIRC");
        out.extend_from_slice(&(hirc.len() as u32).to_le_bytes());
        out.extend_from_slice(&hirc);
    }
    out
}

#[test]
fn wwise_hash_is_case_insensitive_fnv1() {
    assert_eq!(
        wwise_hash("Viego_Skin43_SFX_events"),
        wwise_hash("viego_skin43_sfx_events")
    );
    assert_eq!(wwise_hash("init"), 1_355_168_291);
}

#[test]
fn pad_bnk_exact_extends_bkhd_and_keeps_hirc_intact() {
    let raw = sample_bank("viego_skin43_sfx_events", true);
    let orig_end = bkhd_end(&raw).expect("bkhd");
    let padded = pad_bnk_exact(&raw, raw.len() + 2048).expect("pad");
    assert_eq!(padded.len(), raw.len() + 2048);
    assert_eq!(bkhd_end(&padded).expect("new bkhd"), orig_end + 2048);
    assert_eq!(&padded[orig_end + 2048..], &raw[orig_end..]);
    assert!(padded[orig_end..orig_end + 2048].iter().all(|&b| b == 0));
}

#[test]
fn retarget_bnk_id_updates_header_and_hirc_play_action() {
    let raw = sample_bank("viego_skin43_sfx_events", true);
    let target = "assets/sounds/wwise2016/sfx/shared/mode_ruby_global_sfx_events.bnk";
    let moved = retarget_bnk_id(&raw, target).expect("retarget");
    let expected = wwise_hash("mode_ruby_global_sfx_events");
    assert_eq!(read_u32(&moved, 12), expected);
    let end = bkhd_end(&moved).expect("bkhd");
    let body_start = end + 8 + 4 + 5;
    let body_len = read_u32(&moved, end + 8 + 4 + 1) as usize;
    assert_eq!(read_u32(&moved, body_start + body_len - 8), expected);
}

#[test]
fn align_bnk_raw_solves_checksum_inside_bkhd_padding() {
    let raw = sample_bank("viego_skin43_sfx_events", true);
    let target = "assets/sounds/wwise2016/sfx/shared/mode_ruby_global_sfx_events.bnk";
    let slot_size = 8192usize;
    let slot_ck = 0xDEAD_BEEF_1234_5678u64;
    let aligned = align_bnk_raw(&raw, Some(target), slot_size, slot_ck).expect("align raw bnk");
    assert_eq!(aligned.len(), slot_size);
    assert_eq!(xxh3_64(&aligned), slot_ck);
    assert_eq!(
        read_u32(&aligned, 12),
        wwise_hash("mode_ruby_global_sfx_events")
    );
    let orig_end = bkhd_end(&raw).expect("end");
    let new_end = bkhd_end(&aligned).expect("new end");
    assert_eq!(new_end - orig_end, slot_size - raw.len());
    assert_eq!(&aligned[new_end..new_end + 4], b"HIRC");
}

#[test]
fn align_bnk_zstd_retargets_and_matches_slot_spec() {
    let raw = sample_bank("lux_skin07_sfx_events", true);
    let target = "assets/sounds/wwise2016/sfx/shared/env_map11_bloom2025_events.bnk";
    let csz = 4096usize;
    let usz = 8192usize;
    let ck = 0x1122_3344_5566_7788u64;
    let aligned = align_bnk_zstd(&raw, Some(target), csz, usz, ck).expect("align zstd bnk");
    assert_eq!(aligned.len(), csz);
    assert_eq!(xxh3_64(&aligned), ck);
    let decoded = zstd::decode_all(&aligned[..]).expect("decode");
    assert_eq!(decoded.len(), usz);
    assert_eq!(
        read_u32(&decoded, 12),
        wwise_hash("env_map11_bloom2025_events")
    );
}

#[test]
fn raw_slot_takes_rejects_sensitive_magics() {
    assert!(!raw_slot_takes(b"PROP1234", 10_000));
    assert!(!raw_slot_takes(b"BKHD1234", 10_000));
    assert!(!raw_slot_takes(b"TEX\x001234", 10_000));
    assert!(!raw_slot_takes(b"DDS 1234", 10_000));
    assert!(raw_slot_takes(&[0x33, 0x22, 0x11, 0x00, 1, 2], 10_000));
    assert!(!raw_slot_takes(&[0x33, 0x22, 0x11, 0x00], 2000));
}
