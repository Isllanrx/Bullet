use super::super::dxt::encode_dxt5;
use super::write_u32;
use crate::simd::downsample_bgra_2x;

const BLOCK: usize = 16;

pub(super) fn rgb(packed: u16) -> [u16; 3] {
    let (red, green, blue) = (packed >> 11, packed >> 5 & 0x3f, packed & 0x1f);
    [
        blue << 3 | blue >> 2,
        green << 2 | green >> 4,
        red << 3 | red >> 2,
    ]
}

fn color_palette(block: &[u8]) -> [[u16; 3]; 4] {
    let first = rgb(u16::from_le_bytes([block[0], block[1]]));
    let second = rgb(u16::from_le_bytes([block[2], block[3]]));
    let third = |a: [u16; 3], b: [u16; 3]| [0, 1, 2].map(|c| (2 * a[c] + b[c]) / 3);
    [first, second, third(first, second), third(second, first)]
}

fn alpha_palette(first: u16, second: u16) -> [u16; 8] {
    let mut palette = [first, second, 0, 0, 0, 0, 0, 255];
    let steps: u16 = if first > second { 7 } else { 5 };
    for code in 1..steps {
        palette[usize::from(code) + 1] = ((steps - code) * first + code * second) / steps;
    }
    palette
}

pub(super) fn bc3_to_bgra(blocks: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let across = width / 4;
    let needed = across.checked_mul(height / 4)?.checked_mul(BLOCK)?;
    let blocks = blocks.get(..needed)?;
    let mut out = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
    for (nth, block) in blocks.chunks_exact(BLOCK).enumerate() {
        let alphas = alpha_palette(u16::from(block[0]), u16::from(block[1]));
        let alpha_codes = block[2..8]
            .iter()
            .rev()
            .fold(0u64, |codes, &byte| codes << 8 | u64::from(byte));
        let colors = color_palette(&block[8..12]);
        let color_codes = u32::from_le_bytes([block[12], block[13], block[14], block[15]]);
        for texel in 0..16 {
            let x = nth % across * 4 + texel % 4;
            let y = nth / across * 4 + texel / 4;
            let color = colors[(color_codes >> (2 * texel) & 3) as usize];
            let alpha = alphas[(alpha_codes >> (3 * texel) & 7) as usize];
            let pixel = out.get_mut((y * width + x) * 4..(y * width + x) * 4 + 4)?;
            pixel.copy_from_slice(&[color[0] as u8, color[1] as u8, color[2] as u8, alpha as u8]);
        }
    }
    Some(out)
}

pub(super) fn halved_bc3(
    header: &[u8],
    body: &[u8],
    width: u32,
    height: u32,
) -> Vec<(Vec<u8>, u32, u32)> {
    let (mut width, mut height) = (width as usize, height as usize);
    let halves = |width: usize, height: usize| {
        width >= 8 && height >= 8 && width % 8 == 0 && height % 8 == 0
    };
    let mut out = Vec::new();
    if !halves(width, height) {
        return out;
    }
    let Some(mut pixels) = bc3_to_bgra(body, width, height) else {
        return out;
    };
    while halves(width, height) {
        let Some(next) = downsample_bgra_2x(&pixels, width, height) else {
            break;
        };
        width /= 2;
        height /= 2;
        let blocks = encode_dxt5(&next, width as u32, height as u32);
        let mut frame = header.to_vec();
        write_u32(&mut frame, 12, height as u32);
        write_u32(&mut frame, 16, width as u32);
        write_u32(&mut frame, 20, blocks.len() as u32);
        frame.extend_from_slice(&blocks);
        out.push((frame, width as u32, height as u32));
        pixels = next;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{DDS_HEADER, read_u32, smaller_textures};
    use super::*;

    #[test]
    fn a_block_texture_without_mips_is_offered_at_half_size() {
        let mut dds = b"DDS ".to_vec();
        dds.resize(DDS_HEADER, 0);
        write_u32(&mut dds, 12, 16);
        write_u32(&mut dds, 16, 16);
        write_u32(&mut dds, 80, 0x4);
        dds[84..88].copy_from_slice(b"DXT5");
        let block = [
            128, 128, 0, 0, 0, 0, 0, 0, 0x1f, 0xf8, 0x1f, 0xf8, 0, 0, 0, 0,
        ];
        for _ in 0..16 {
            dds.extend_from_slice(&block);
        }

        let offered = smaller_textures(&dds);

        let (half, width, height) = offered.first().expect("half size");
        assert_eq!((*width, *height), (8, 8));
        assert_eq!(half.len(), DDS_HEADER + 4 * BLOCK);
        assert_eq!(read_u32(half, 20), 64);
        let decoded = bc3_to_bgra(&half[DDS_HEADER..], 8, 8).expect("blocks");
        assert_eq!(&decoded[..4], &[255, 0, 255, 128]);
    }
}
