use super::super::tex::{TEX_DXT1, TEX_DXT5, TEX_HEADER, TEX_MAGIC};
use super::{DDS_HEADER, DDS_MAGIC, read_u32, write_u32};

const BC3_BLOCK: usize = 16;
const BC1_BLOCK: usize = 8;
const FOURCC: std::ops::Range<usize> = 84..88;
const LINEAR_SIZE_FLAG: u32 = 0x8_0000;

fn alpha_is_full(block: &[u8]) -> bool {
    let (first, second) = (u64::from(block[0]), u64::from(block[1]));
    let codes = block[2..8]
        .iter()
        .rev()
        .fold(0u64, |codes, &byte| codes << 8 | u64::from(byte));
    (0..16).all(|texel| {
        let alpha = match codes >> (3 * texel) & 7 {
            0 => first,
            1 => second,
            code if first > second => ((8 - code) * first + (code - 1) * second) / 7,
            6 => 0,
            7 => 255,
            code => ((6 - code) * first + (code - 1) * second) / 5,
        };
        alpha == 255
    })
}

fn bc1_block(color: &[u8]) -> [u8; BC1_BLOCK] {
    let mut out = [0u8; BC1_BLOCK];
    out.copy_from_slice(color);
    let first = u16::from_le_bytes([color[0], color[1]]);
    let second = u16::from_le_bytes([color[2], color[3]]);
    if first < second {
        out[..2].copy_from_slice(&color[2..4]);
        out[2..4].copy_from_slice(&color[..2]);
        for byte in &mut out[4..] {
            *byte ^= 0x55;
        }
    } else if first == second {
        out[4..].fill(0);
    }
    out
}

fn without_alpha(blocks: &[u8], out: &mut Vec<u8>) -> Option<()> {
    if blocks.is_empty() || blocks.len() % BC3_BLOCK != 0 {
        return None;
    }
    for block in blocks.chunks_exact(BC3_BLOCK) {
        let (alpha, color) = block.split_at(BC1_BLOCK);
        if !alpha_is_full(alpha) {
            return None;
        }
        out.extend_from_slice(&bc1_block(color));
    }
    Some(())
}

#[must_use]
pub fn opaque_bc3_as_bc1(data: &[u8]) -> Option<Vec<u8>> {
    if data.starts_with(&TEX_MAGIC) {
        if data.len() < TEX_HEADER || data[9] != TEX_DXT5 {
            return None;
        }
        let mut out = data[..TEX_HEADER].to_vec();
        out[9] = TEX_DXT1;
        without_alpha(&data[TEX_HEADER..], &mut out)?;
        return Some(out);
    }
    if data.len() < DDS_HEADER || !data.starts_with(&DDS_MAGIC) || &data[FOURCC] != b"DXT5" {
        return None;
    }
    let mut out = data[..DDS_HEADER].to_vec();
    out[FOURCC].copy_from_slice(b"DXT1");
    if read_u32(data, 8) & LINEAR_SIZE_FLAG != 0 {
        write_u32(&mut out, 20, read_u32(data, 20) / 2);
    }
    without_alpha(&data[DDS_HEADER..], &mut out)?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bc3_block(alpha: [u8; 2], codes: u8, first: u16, second: u16) -> Vec<u8> {
        let mut block = vec![alpha[0], alpha[1]];
        block.extend_from_slice(&[codes; 6]);
        block.extend_from_slice(&first.to_le_bytes());
        block.extend_from_slice(&second.to_le_bytes());
        block.extend_from_slice(&[0b1110_0100; 4]);
        block
    }

    fn tex(blocks: &[u8]) -> Vec<u8> {
        let mut out = TEX_MAGIC.to_vec();
        out.extend_from_slice(&[4, 0, 4, 0, 1, TEX_DXT5, 0, 0]);
        out.extend_from_slice(blocks);
        out
    }

    fn colors(first: u16, second: u16, four_colors: bool) -> [u32; 4] {
        let (a, b) = (u32::from(first), u32::from(second));
        if four_colors {
            [a * 3, b * 3, a * 2 + b, a + b * 2]
        } else {
            [a * 3, b * 3, (a + b) * 3 / 2, u32::MAX]
        }
    }

    fn texels(color: &[u8], bc3: bool) -> Vec<u32> {
        let first = u16::from_le_bytes([color[0], color[1]]);
        let second = u16::from_le_bytes([color[2], color[3]]);
        let palette = colors(first, second, bc3 || first > second);
        let codes = u32::from_le_bytes([color[4], color[5], color[6], color[7]]);
        (0..16)
            .map(|texel| palette[(codes >> (2 * texel) & 3) as usize])
            .collect()
    }

    #[test]
    fn opaque_blocks_keep_every_texel_in_any_endpoint_order() {
        for (first, second) in [(900, 30), (30, 900), (500, 500)] {
            let block = bc3_block([255, 255], 0, first, second);
            let out = opaque_bc3_as_bc1(&tex(&block)).expect("opaque");

            assert_eq!(out.len(), TEX_HEADER + BC1_BLOCK);
            assert_eq!(out[9], TEX_DXT1);
            assert_eq!(texels(&out[TEX_HEADER..], false), texels(&block[8..], true));
        }
    }

    #[test]
    fn a_translucent_texel_keeps_the_alpha_format() {
        let low = bc3_block([255, 0], 0b0100_1001, 1, 2);
        let six_step_zero = bc3_block([255, 255], 0b1011_0110, 1, 2);

        assert_eq!(opaque_bc3_as_bc1(&tex(&low)), None);
        assert_eq!(opaque_bc3_as_bc1(&tex(&six_step_zero)), None);
        assert_eq!(opaque_bc3_as_bc1(&tex(&[])), None);
        assert_eq!(opaque_bc3_as_bc1(b"PROP"), None);
    }

    #[test]
    fn an_old_dds_icon_becomes_half_as_large() {
        let mut dds = DDS_MAGIC.to_vec();
        dds.resize(DDS_HEADER, 0);
        write_u32(&mut dds, 8, LINEAR_SIZE_FLAG);
        write_u32(&mut dds, 20, 4096);
        dds[FOURCC].copy_from_slice(b"DXT5");
        for _ in 0..256 {
            dds.extend(bc3_block([255, 255], 0, 7, 3));
        }

        let out = opaque_bc3_as_bc1(&dds).expect("opaque");

        assert_eq!((dds.len(), out.len()), (4224, 2176));
        assert_eq!(&out[FOURCC], b"DXT1");
        assert_eq!(read_u32(&out, 20), 2048);
    }
}
