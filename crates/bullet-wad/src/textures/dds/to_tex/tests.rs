use super::*;

fn tex(format: u8, width: u16, height: u16, mipmaps: bool) -> Vec<u8> {
    let block = match format {
        TEX_DXT1 => Some(8),
        TEX_DXT5 => Some(16),
        _ => None,
    };
    let mut out = TEX_MAGIC.to_vec();
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&[1, format, 0, u8::from(mipmaps)]);
    let (mut w, mut h) = (u32::from(width), u32::from(height));
    let mut sizes = vec![dds_level_size(block, 32, w, h)];
    while mipmaps && (w > 1 || h > 1) {
        (w, h) = ((w / 2).max(1), (h / 2).max(1));
        sizes.push(dds_level_size(block, 32, w, h));
    }
    let body: u64 = sizes.iter().sum();
    out.extend((0..body).map(|i| (i * 31 % 251) as u8));
    out
}

fn message(result: Result<Vec<u8>, WadError>) -> String {
    result.expect_err("refused").to_string()
}

#[test]
fn every_format_the_game_ships_survives_the_round_trip() {
    for format in [TEX_DXT1, TEX_DXT5, TEX_BGRA8] {
        for (width, height, mipmaps) in [
            (64, 64, true),
            (64, 16, true),
            (4, 8, true),
            (64, 64, false),
            (308, 560, false),
        ] {
            let original = tex(format, width, height, mipmaps);
            let dds = tex_to_dds(&original).expect("dds");
            assert!(is_dds(&dds));
            assert_eq!(
                dds_to_tex(&dds).expect("tex"),
                original,
                "format {format} {width}x{height} mipmaps {mipmaps}"
            );
        }
    }
}

#[test]
fn an_incomplete_mip_chain_keeps_only_the_full_size_image() {
    let whole = tex_to_dds(&tex(TEX_DXT5, 64, 64, true)).expect("dds");
    let top = &whole[DDS_HEADER..DDS_HEADER + 16 * 16 * 16];
    let mut fewer_declared = whole.clone();
    write_u32(&mut fewer_declared, 28, 5);
    let mut fewer_stored = whole.clone();
    fewer_stored.truncate(whole.len() - 1);
    for dds in [fewer_declared, fewer_stored] {
        let tex = dds_to_tex(&dds).expect("tex");
        assert_eq!(tex[8..12], [1, TEX_DXT5, 0, 0]);
        assert_eq!(&tex[TEX_HEADER..], top);
    }
}

#[test]
fn mipmaps_of_a_size_that_is_not_a_power_of_two_are_left_out() {
    let dds = tex_to_dds(&tex(TEX_DXT1, 48, 64, true)).expect("dds");
    let tex = dds_to_tex(&dds).expect("tex");
    assert_eq!(tex[11], 0);
    assert_eq!(tex.len(), TEX_HEADER + 12 * 16 * 8);
}

#[test]
fn other_formats_are_refused_by_name() {
    let good = tex_to_dds(&tex(TEX_DXT5, 8, 8, false)).expect("dds");
    let with = |at: usize, value: u32| {
        let mut dds = good.clone();
        write_u32(&mut dds, at, value);
        dds_to_tex(&dds)
    };
    assert!(message(with(84, u32::from_le_bytes(*b"DX10"))).contains("DX10"));
    assert!(message(with(84, u32::from_le_bytes(*b"DXT3"))).contains("DXT3"));
    assert!(message(with(112, 0xFE00)).contains("cube map"));
    assert!(message(with(112, 0x20_0000)).contains("volume"));
    assert!(message(with(16, 6)).contains("6x8"));
    assert!(message(with(16, 0)).contains("0x8"));
    assert!(message(with(12, 65_536)).contains("8x65536"));

    let bgra = tex_to_dds(&tex(TEX_BGRA8, 8, 8, false)).expect("dds");
    for (at, value) in [(80, 0x40), (88, 24), (92, 0xFF)] {
        let mut dds = bgra.clone();
        write_u32(&mut dds, at, value);
        assert!(matches!(
            dds_to_tex(&dds),
            Err(WadError::UnsupportedTexture(_))
        ));
    }
}

#[test]
fn truncated_files_are_refused_at_every_length() {
    let dds = tex_to_dds(&tex(TEX_DXT1, 16, 16, false)).expect("dds");
    for len in 0..dds.len() {
        assert!(matches!(
            dds_to_tex(&dds[..len]),
            Err(WadError::InvalidTexture(_))
        ));
    }
    assert!(dds_to_tex(&dds).is_ok());
}
