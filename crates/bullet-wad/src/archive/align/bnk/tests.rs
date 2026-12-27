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

fn bank_with_media(media: &[u8]) -> Vec<u8> {
    let mut out = sample_bank("viego_skin43_sfx_audio", false);
    out.extend_from_slice(b"DIDX");
    out.extend_from_slice(&12u32.to_le_bytes());
    for value in [77u32, 0, media.len() as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(b"DATA");
    out.extend_from_slice(&(media.len() as u32).to_le_bytes());
    out.extend_from_slice(media);
    out.extend_from_slice(b"HIRC");
    out.extend_from_slice(&4u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out
}

fn media_start(bank: &[u8]) -> usize {
    bank.windows(4).position(|tag| tag == b"DATA").unwrap() + 8
}

#[test]
fn a_padded_bank_keeps_its_media_on_a_sixteen_byte_boundary() {
    let media = [9u8; 40];
    let raw = bank_with_media(&media);
    assert_ne!(media_start(&raw) % 16, 0);

    for slack in 15..48 {
        let padded = pad_bnk_exact(&raw, raw.len() + slack).unwrap();

        let at = media_start(&padded);
        let size = read_u32(&padded, at - 4) as usize;
        assert_eq!(padded.len(), raw.len() + slack, "slack {slack}");
        assert_eq!(at % 16, 0, "slack {slack}");
        assert_eq!(&padded[at..at + media.len()], &media, "slack {slack}");
        assert!(
            (media.len()..media.len() + 16).contains(&size),
            "slack {slack}"
        );
        assert_eq!(
            &padded[at + size..],
            &raw[raw.len() - 12..],
            "slack {slack}"
        );
    }
}

#[test]
fn a_bank_in_a_raw_slot_keeps_its_media_aligned() {
    let raw = bank_with_media(&[9u8; 40]);
    for slot_size in [8192usize, 8193, 8207] {
        let aligned = align_bnk_raw(&raw, None, slot_size, 0x1234_5678).unwrap();

        assert_eq!(aligned.len(), slot_size);
        assert_eq!(xxh3_64(&aligned), 0x1234_5678);
        assert_eq!(media_start(&aligned) % 16, 0);
    }
}

#[test]
fn a_bank_with_trailing_bytes_that_are_no_section_is_still_padded() {
    let mut raw = sample_bank("viego_skin43_sfx_events", false);
    raw.extend_from_slice(&[0xAB; 40]);

    let padded = pad_bnk_exact(&raw, raw.len() + 64).expect("pad");

    assert_eq!(padded.len(), raw.len() + 64);
    assert!(padded.ends_with(&[0xAB; 40]));
}

#[test]
fn a_bank_whose_media_section_is_cut_short_is_refused() {
    let mut raw = bank_with_media(&[9u8; 40]);
    let at = media_start(&raw);
    raw[at - 4..at].copy_from_slice(&4096u32.to_le_bytes());

    assert!(matches!(
        pad_bnk_exact(&raw, raw.len() + 64),
        Err(AlignError::InvalidBank(_))
    ));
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
