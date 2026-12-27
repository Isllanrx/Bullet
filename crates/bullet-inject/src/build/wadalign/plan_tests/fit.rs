use super::*;
use bullet_wad::writer::{WadWriter, optimal_raw};
use std::sync::atomic::AtomicBool;

fn entry(hash: u64, payload: &[u8]) -> ModEntry {
    ModEntry {
        path: String::new(),
        hash,
        game_wad: None,
        data: zstd::bulk::compress(payload, 1).expect("zstd"),
        compression: CompressionType::Zstd,
        uncompressed_size: payload.len(),
        checksum: 1,
    }
}

#[test]
fn a_game_file_too_small_to_be_listed_is_satisfied_by_its_own_content() {
    let payload = vec![0x5Au8; 179];
    let archive = std::env::temp_dir().join(format!("bullet-tiny-{}.wad", std::process::id()));
    let mut writer = WadWriter::default();
    writer.insert(0x42, optimal_raw(payload.clone()).expect("raw"));
    std::fs::write(&archive, writer.to_bytes().expect("wad")).expect("write");
    let in_archive = |bytes: &[u8]| ModEntry {
        game_wad: Some(archive.clone()),
        ..entry(0x42, bytes)
    };
    let cancel = AtomicBool::new(false);

    let same = compute(&HostIndex::new(), &[in_archive(&payload)], &cancel).expect("compute");
    let other =
        compute(&HostIndex::new(), &[in_archive(&[0x17u8; 179])], &cancel).expect("compute");
    std::fs::remove_file(&archive).expect("remove");

    assert_eq!(same.satisfied, 1);
    assert!(same.overflow.is_empty());
    assert_eq!(other.satisfied, 0);
    assert_eq!(other.overflow.len(), 1);
}

#[test]
fn an_opaque_dxt5_icon_takes_a_dxt1_slot_as_dxt1() {
    let mut icon = b"DDS ".to_vec();
    icon.resize(128, 0);
    icon[4..8].copy_from_slice(&124u32.to_le_bytes());
    icon[12..16].copy_from_slice(&64u32.to_le_bytes());
    icon[16..20].copy_from_slice(&64u32.to_le_bytes());
    icon[76..80].copy_from_slice(&32u32.to_le_bytes());
    icon[80..84].copy_from_slice(&4u32.to_le_bytes());
    icon[84..88].copy_from_slice(b"DXT5");
    for block in 0..256u16 {
        icon.extend_from_slice(&[255, 255, 0, 0, 0, 0, 0, 0]);
        let color = block.to_le_bytes();
        icon.extend_from_slice(&[color[0], color[1], 0, 0, 0, 0, 0, 0]);
    }
    let mut own = slot(0x7, 2000, 0x1122_3344, CompressionType::Zstd);
    own.spec.usz = 2176;

    let chunk = align_payload_into(&own, &icon, 0, false).expect("fits as DXT1");

    let written = zstd::decode_all(&chunk[..]).expect("zstd");
    assert_eq!(written.len(), 2176);
    assert_eq!(&written[84..88], b"DXT1");
}
