use super::tex::{TEX_BGRA8, TEX_DXT1, TEX_DXT5, TEX_HEADER, TEX_MAGIC};
use crate::error::WadError;

mod opaque;
mod resize;
mod shrink;
mod to_tex;

pub use opaque::opaque_bc3_as_bc1;
pub use resize::resized_tex;
pub use to_tex::{dds_to_tex, is_dds};

const DDS_MAGIC: [u8; 4] = *b"DDS ";
const DDS_HEADER: usize = 128;

#[derive(Clone, Copy)]
enum Kind {
    Block(&'static [u8; 4], u64),
    Bgra,
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn read_u32(buf: &[u8], offset: usize) -> u32 {
    match buf.get(offset..offset + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
    if let Some(slot) = buf.get_mut(offset..offset + 4) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

pub fn tex_to_dds(tex: &[u8]) -> Result<Vec<u8>, WadError> {
    if tex.len() < TEX_HEADER || tex[0..4] != TEX_MAGIC {
        return Err(WadError::InvalidTexture("not a TEX file"));
    }
    let w = u16::from_le_bytes([tex[4], tex[5]]) as u64;
    let h = u16::from_le_bytes([tex[6], tex[7]]) as u64;
    let format = tex[9];
    let flags = tex[11];
    if w == 0 || h == 0 || flags & !1 != 0 {
        return Err(WadError::InvalidTexture(
            "unsupported TEX flags or dimensions",
        ));
    }
    let has_mipmaps = flags & 1 != 0;
    let kind = match format {
        f if f == TEX_DXT1 => Kind::Block(b"DXT1", 8),
        f if f == TEX_DXT5 => Kind::Block(b"DXT5", 16),
        f if f == TEX_BGRA8 => Kind::Bgra,
        _ => return Err(WadError::InvalidTexture("unsupported TEX format")),
    };
    let level = |mw: u64, mh: u64| match kind {
        Kind::Block(_, block) => mw.div_ceil(4).max(1) * mh.div_ceil(4).max(1) * block,
        Kind::Bgra => mw * mh * 4,
    };

    let mut sizes: Vec<u64> = Vec::new();
    let (mut mw, mut mh) = (w, h);
    loop {
        sizes.push(level(mw, mh));
        if !has_mipmaps || (mw == 1 && mh == 1) {
            break;
        }
        mw = (mw / 2).max(1);
        mh = (mh / 2).max(1);
    }

    let body = &tex[TEX_HEADER..];
    let total: u64 = sizes.iter().sum();
    if total > body.len() as u64 {
        return Err(WadError::InvalidTexture(
            "TEX body smaller than its mipmaps",
        ));
    }

    let mut mips: Vec<&[u8]> = Vec::with_capacity(sizes.len());
    let mut pos: usize = 0;
    for n in sizes.iter().rev() {
        let n = *n as usize;
        let slice = body.get(pos..pos + n).ok_or(WadError::InvalidTexture(
            "TEX body smaller than its mipmaps",
        ))?;
        mips.push(slice);
        pos += n;
    }
    mips.reverse();

    let count = mips.len() as u32;
    let four = match kind {
        Kind::Block(fourcc, _) => Some(fourcc),
        Kind::Bgra => None,
    };
    let top = mips.first().map(|m| m.len()).unwrap_or(0) as u32;

    let mut dds_flags: u32 = 0x1 | 0x2 | 0x4 | 0x1000;
    if count > 1 {
        dds_flags |= 0x20000;
    }
    dds_flags |= if four.is_some() { 0x80000 } else { 0x8 };
    let mut caps: u32 = 0x1000;
    if count > 1 {
        caps |= 0x40_0008;
    }

    let mut dds = Vec::with_capacity(DDS_HEADER + total as usize);
    dds.extend_from_slice(&DDS_MAGIC);
    push_u32(&mut dds, 124);
    push_u32(&mut dds, dds_flags);
    push_u32(&mut dds, h as u32);
    push_u32(&mut dds, w as u32);
    push_u32(&mut dds, top);
    push_u32(&mut dds, 0);
    push_u32(&mut dds, count);
    dds.extend_from_slice(&[0u8; 44]);
    push_u32(&mut dds, 32);
    match four {
        Some(fourcc) => {
            push_u32(&mut dds, 0x4);
            dds.extend_from_slice(fourcc);
            push_u32(&mut dds, 0);
            push_u32(&mut dds, 0);
            push_u32(&mut dds, 0);
            push_u32(&mut dds, 0);
            push_u32(&mut dds, 0);
        }
        None => {
            push_u32(&mut dds, 0x41);
            dds.extend_from_slice(&[0, 0, 0, 0]);
            push_u32(&mut dds, 32);
            push_u32(&mut dds, 0x00FF_0000);
            push_u32(&mut dds, 0x0000_FF00);
            push_u32(&mut dds, 0x0000_00FF);
            push_u32(&mut dds, 0xFF00_0000);
        }
    }
    push_u32(&mut dds, caps);
    push_u32(&mut dds, 0);
    push_u32(&mut dds, 0);
    push_u32(&mut dds, 0);
    push_u32(&mut dds, 0);
    for m in &mips {
        dds.extend_from_slice(m);
    }
    Ok(dds)
}

fn dds_block(fourcc: &[u8; 4]) -> Option<u64> {
    match fourcc {
        b"DXT1" | b"ATI1" | b"BC4U" => Some(8),
        b"DXT3" | b"DXT5" | b"ATI2" | b"BC5U" => Some(16),
        _ => None,
    }
}

fn dds_level_size(block: Option<u64>, bits: u32, w: u32, h: u32) -> u64 {
    match block {
        Some(b) => {
            ((w as u64).div_ceil(4).max(1) * (h as u64).div_ceil(4).max(1)).saturating_mul(b)
        }
        None => ((w as u64) * (h as u64)).saturating_mul(bits as u64) / 8,
    }
}

pub fn smaller_textures(data: &[u8]) -> Vec<(Vec<u8>, u32, u32)> {
    let converted = if data.len() >= 4 && data[0..4] == TEX_MAGIC {
        match tex_to_dds(data) {
            Ok(d) => Some(d),
            Err(_) => return Vec::new(),
        }
    } else {
        None
    };
    let dds: &[u8] = converted.as_deref().unwrap_or(data);
    if dds.len() < DDS_HEADER || dds[0..4] != DDS_MAGIC {
        return Vec::new();
    }

    let mut h = read_u32(dds, 12);
    let mut w = read_u32(dds, 16);
    let mut mips = read_u32(dds, 28);
    let fourcc = [dds[84], dds[85], dds[86], dds[87]];
    let pf_flags = read_u32(dds, 80);
    let bits = read_u32(dds, 88);
    let compressed = pf_flags & 0x4 != 0;
    let block = dds_block(&fourcc);
    if fourcc == *b"DX10" || (compressed && block.is_none()) || (!compressed && bits == 0) {
        return Vec::new();
    }

    let mut header = dds[..DDS_HEADER].to_vec();
    let mut body = dds[DDS_HEADER..].to_vec();
    let mut out = Vec::new();
    while mips > 1 && w > 1 && h > 1 {
        let top = dds_level_size(if compressed { block } else { None }, bits, w, h);
        if top > body.len() as u64 {
            return out;
        }
        body.drain(0..top as usize);
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        mips -= 1;
        write_u32(&mut header, 12, h);
        write_u32(&mut header, 16, w);
        let pitch = if compressed {
            dds_level_size(block, bits, w, h)
        } else {
            (w as u64) * (bits as u64) / 8
        };
        write_u32(&mut header, 20, pitch as u32);
        write_u32(&mut header, 28, mips);
        if mips == 1 {
            let cleared = read_u32(&header, 8) & !0x20000;
            write_u32(&mut header, 8, cleared);
        }
        let mut frame = header.clone();
        frame.extend_from_slice(&body);
        out.push((frame, w, h));
    }
    if out.is_empty() && !compressed && bits == 32 && mips <= 1 && w >= 4 && h >= 4 {
        let mut cur_w = w as usize;
        let mut cur_h = h as usize;
        let mut cur_body = body;
        while cur_w >= 4 && cur_h >= 4 {
            let Some(next) = crate::simd::downsample_bgra_2x(&cur_body, cur_w, cur_h) else {
                break;
            };
            cur_w /= 2;
            cur_h /= 2;
            write_u32(&mut header, 12, cur_h as u32);
            write_u32(&mut header, 16, cur_w as u32);
            write_u32(&mut header, 20, (cur_w * 4) as u32);
            write_u32(&mut header, 28, 1);
            let cleared = read_u32(&header, 8) & !0x20000;
            write_u32(&mut header, 8, cleared);
            let mut frame = header.clone();
            frame.extend_from_slice(&next);
            out.push((frame, cur_w as u32, cur_h as u32));
            cur_body = next;
        }
    } else if out.is_empty() && mips <= 1 && fourcc == *b"DXT5" {
        out = shrink::halved_bc3(&header, &body, w, h);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_impossible_size_in_the_header_offers_no_smaller_texture() {
        let whole_blocks = 1 << 20;
        for (flags, fourcc, side, levels) in [
            (4u32, *b"DXT5", u32::MAX, 9),
            (4, *b"DXT5", whole_blocks, 1),
            (0x41, [0; 4], u32::MAX, 9),
            (0x41, [0; 4], whole_blocks, 1),
        ] {
            let mut dds = b"DDS ".to_vec();
            dds.resize(DDS_HEADER + 64, 0);
            for (at, value) in [
                (12, side),
                (16, side),
                (28, levels),
                (80, flags),
                (88, u32::MAX),
            ] {
                write_u32(&mut dds, at, value);
            }
            dds[84..88].copy_from_slice(&fourcc);
            assert!(smaller_textures(&dds).is_empty());
        }
    }

    fn bgra_tex(width: u16, height: u16) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(b"TEX\x00");
        t.extend_from_slice(&width.to_le_bytes());
        t.extend_from_slice(&height.to_le_bytes());
        t.push(0);
        t.push(TEX_BGRA8);
        t.push(0);
        t.push(0);
        t.resize(TEX_HEADER + width as usize * height as usize * 4, 0x55);
        t
    }

    #[test]
    fn converts_small_bgra_tex_to_dds() {
        let dds = tex_to_dds(&bgra_tex(4, 4)).expect("convertible");
        assert_eq!(&dds[0..4], b"DDS ");
        assert_eq!(dds.len(), DDS_HEADER + 4 * 4 * 4);
        assert_eq!(read_u32(&dds, 4), 124);
        assert_eq!(read_u32(&dds, 12), 4);
        assert_eq!(read_u32(&dds, 16), 4);
        assert_eq!(read_u32(&dds, 28), 1);
    }

    #[test]
    fn converts_dxt5_tex_with_mipmaps() {
        let mut t = Vec::new();
        t.extend_from_slice(b"TEX\x00");
        t.extend_from_slice(&8u16.to_le_bytes());
        t.extend_from_slice(&8u16.to_le_bytes());
        t.push(0);
        t.push(TEX_DXT5);
        t.push(0);
        t.push(1);
        let body = 64 + 16 + 16 + 16;
        t.resize(TEX_HEADER + body, 0);
        let dds = tex_to_dds(&t).expect("convertible");
        assert_eq!(&dds[0..4], b"DDS ");
        assert_eq!(&dds[84..88], b"DXT5");
        assert_eq!(read_u32(&dds, 28), 4);
        assert_eq!(dds.len(), DDS_HEADER + body);
    }

    #[test]
    fn rejects_non_texture_and_truncated() {
        assert!(matches!(
            tex_to_dds(b"NOPE\x00\x00\x00\x00\x00\x00\x00\x00"),
            Err(WadError::InvalidTexture(_))
        ));
        let mut short = bgra_tex(4, 4);
        short.truncate(TEX_HEADER + 8);
        assert!(matches!(
            tex_to_dds(&short),
            Err(WadError::InvalidTexture(_))
        ));
    }

    #[test]
    fn smaller_textures_drops_top_levels() {
        let mut t = Vec::new();
        t.extend_from_slice(b"TEX\x00");
        t.extend_from_slice(&8u16.to_le_bytes());
        t.extend_from_slice(&8u16.to_le_bytes());
        t.push(0);
        t.push(TEX_DXT5);
        t.push(0);
        t.push(1);
        t.resize(TEX_HEADER + 64 + 16 + 16 + 16, 0);
        let smaller = smaller_textures(&t);
        assert!(!smaller.is_empty());
        let (_, w, h) = smaller[0];
        assert_eq!((w, h), (4, 4));
        assert_eq!(&smaller[0].0[0..4], b"DDS ");
    }

    #[test]
    fn smaller_textures_empty_for_non_texture() {
        assert!(smaller_textures(b"random bytes here").is_empty());
    }

    #[test]
    fn smaller_textures_downsamples_unmipped_bgra_with_simd() {
        let tex = bgra_tex(8, 8);
        let smaller = smaller_textures(&tex);
        assert_eq!(smaller.len(), 2);
        assert_eq!((smaller[0].1, smaller[0].2), (4, 4));
        assert_eq!((smaller[1].1, smaller[1].2), (2, 2));
        assert_eq!(smaller[0].0.len(), DDS_HEADER + 4 * 4 * 4);
        assert!(smaller[0].0[DDS_HEADER..].iter().all(|&b| b == 0x55));
    }
}
