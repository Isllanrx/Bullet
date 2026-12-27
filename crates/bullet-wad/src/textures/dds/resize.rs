use super::super::dxt::encode_dxt5;
use super::super::tex::{TEX_BGRA8, TEX_DXT1, TEX_DXT5, TEX_HEADER, tex_info};
use super::shrink::{bc3_to_bgra, rgb};

const BC1_BLOCK: usize = 8;

fn bc1_palette(block: &[u8]) -> [[u8; 4]; 4] {
    let packed = |at: usize| u16::from_le_bytes([block[at], block[at + 1]]);
    let (first, second) = (rgb(packed(0)), rgb(packed(2)));
    let opaque = |color: [u16; 3]| [color[0] as u8, color[1] as u8, color[2] as u8, 255];
    let mix = |near: u16, far: u16| {
        opaque([0, 1, 2].map(|c| (near * first[c] + far * second[c]) / (near + far)))
    };
    if packed(0) > packed(2) {
        [opaque(first), opaque(second), mix(2, 1), mix(1, 2)]
    } else {
        [opaque(first), opaque(second), mix(1, 1), [0; 4]]
    }
}

fn bc1_to_bgra(blocks: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    let across = width / 4;
    let needed = across.checked_mul(height / 4)?.checked_mul(BC1_BLOCK)?;
    let blocks = blocks.get(..needed)?;
    let mut out = vec![0u8; width.checked_mul(height)?.checked_mul(4)?];
    for (nth, block) in blocks.chunks_exact(BC1_BLOCK).enumerate() {
        let palette = bc1_palette(block);
        let codes = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
        for texel in 0..16 {
            let x = nth % across * 4 + texel % 4;
            let y = nth / across * 4 + texel / 4;
            let at = (y * width + x) * 4;
            out.get_mut(at..at + 4)?
                .copy_from_slice(&palette[(codes >> (2 * texel) & 3) as usize]);
        }
    }
    Some(out)
}

fn spans(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = from as f32 / to as f32;
    let reach = scale.max(1.0);
    (0..to)
        .map(|at| {
            let center = (at as f32 + 0.5) * scale - 0.5;
            let first = (center - reach).ceil().max(0.0) as usize;
            let last = ((center + reach).floor().max(0.0) as usize).min(from - 1);
            let weights: Vec<(usize, f32)> = (first..=last)
                .map(|source| (source, 1.0 - (source as f32 - center).abs() / reach))
                .filter(|(_, weight)| *weight > 0.0)
                .collect();
            let total: f32 = weights.iter().map(|(_, weight)| weight).sum();
            weights
                .into_iter()
                .map(|(source, weight)| (source, weight / total))
                .collect()
        })
        .collect()
}

fn resized_bgra(pixels: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    let columns = spans(from.0, to.0);
    let mut narrow = Vec::with_capacity(to.0 * from.1 * 4);
    for row in pixels.chunks_exact(from.0 * 4) {
        for column in &columns {
            for channel in 0..4 {
                let sum: f32 = column
                    .iter()
                    .map(|(x, weight)| f32::from(row[x * 4 + channel]) * weight)
                    .sum();
                narrow.push(sum);
            }
        }
    }
    let stride = to.0 * 4;
    let mut out = Vec::with_capacity(stride * to.1);
    for row in spans(from.1, to.1) {
        for at in 0..stride {
            let sum: f32 = row
                .iter()
                .map(|(y, weight)| narrow[y * stride + at] * weight)
                .sum();
            out.push(sum.round().clamp(0.0, 255.0) as u8);
        }
    }
    out
}

pub fn resized_tex(tex: &[u8], width: u16, height: u16) -> Option<Vec<u8>> {
    let info = tex_info(tex)?;
    let from = (info.width as usize, info.height as usize);
    let to = (usize::from(width), usize::from(height));
    let whole_blocks = |(w, h): (usize, usize)| w > 0 && h > 0 && w % 4 == 0 && h % 4 == 0;
    if info.has_mipmaps || !whole_blocks(from) || !whole_blocks(to) {
        return None;
    }
    let body = tex.get(TEX_HEADER..)?;
    let pixels = match info.format {
        TEX_DXT1 => bc1_to_bgra(body, from.0, from.1)?,
        TEX_DXT5 => bc3_to_bgra(body, from.0, from.1)?,
        TEX_BGRA8 => body.get(..from.0 * from.1 * 4)?.to_vec(),
        _ => return None,
    };
    let mut out = tex.get(..TEX_HEADER)?.to_vec();
    out[4..6].copy_from_slice(&width.to_le_bytes());
    out[6..8].copy_from_slice(&height.to_le_bytes());
    out[9] = TEX_DXT5;
    let resized = resized_bgra(&pixels, from, to);
    out.extend_from_slice(&encode_dxt5(&resized, u32::from(width), u32::from(height)));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::super::super::tex::TEX_MAGIC;
    use super::*;

    fn tex(width: u16, height: u16, format: u8, body: &[u8]) -> Vec<u8> {
        let mut out = TEX_MAGIC.to_vec();
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.extend_from_slice(&[1, format, 0, 0]);
        out.extend_from_slice(body);
        out
    }

    fn pixel(image: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        let at = (y * width + x) * 4;
        [image[at], image[at + 1], image[at + 2], image[at + 3]]
    }

    #[test]
    fn a_compressed_image_keeps_its_halves_when_it_grows() {
        let red = [0x00, 0xf8, 0x00, 0x00, 0, 0, 0, 0];
        let blue = [0x1f, 0x00, 0x00, 0x00, 0, 0, 0, 0];
        let body: Vec<u8> = (0..16)
            .flat_map(|n| if n % 4 < 2 { red } else { blue })
            .collect();

        let grown = resized_tex(&tex(16, 16, TEX_DXT1, &body), 20, 24).expect("resized");

        let info = tex_info(&grown).expect("header");
        assert_eq!((info.width, info.height, info.format), (20, 24, TEX_DXT5));
        let image = bc3_to_bgra(&grown[TEX_HEADER..], 20, 24).expect("decoded");
        assert_eq!(pixel(&image, 20, 1, 1), [0, 0, 255, 255]);
        assert_eq!(pixel(&image, 20, 18, 22), [255, 0, 0, 255]);
    }

    #[test]
    fn a_larger_image_is_averaged_down() {
        let body: Vec<u8> = (0..16 * 16)
            .flat_map(|n| {
                if n % 2 == 0 {
                    [0, 0, 0, 255]
                } else {
                    [200, 200, 200, 255]
                }
            })
            .collect();

        let small = resized_tex(&tex(16, 16, TEX_BGRA8, &body), 4, 4).expect("resized");

        let image = bc3_to_bgra(&small[TEX_HEADER..], 4, 4).expect("decoded");
        assert!(
            image
                .chunks(4)
                .all(|p| p[0].abs_diff(100) < 12 && p[3] == 255)
        );
    }

    #[test]
    fn an_image_that_cannot_be_read_is_refused() {
        assert!(resized_tex(b"not a texture", 8, 8).is_none());
        assert!(resized_tex(&tex(16, 16, TEX_DXT1, &[0; 8]), 8, 8).is_none());
        assert!(resized_tex(&tex(16, 16, 99, &[0; 512]), 8, 8).is_none());
        for format in [TEX_DXT1, TEX_DXT5, TEX_BGRA8] {
            let broken = tex(65532, 65532, format, &[0; 8]);
            assert!(resized_tex(&broken, 308, 560).is_none(), "{format}");
        }
        assert!(resized_tex(&tex(16, 16, TEX_DXT1, &[0; 128]), 6, 8).is_none());
    }
}
