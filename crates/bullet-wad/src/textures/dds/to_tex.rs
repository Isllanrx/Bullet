use super::*;

const CAPS2_CUBEMAP: u32 = 0xFE00;
const CAPS2_VOLUME: u32 = 0x20_0000;
const PIXELS_ALPHA: u32 = 0x1;
const PIXELS_FOURCC: u32 = 0x4;
const PIXELS_RGB: u32 = 0x40;
const BGRA_MASKS: [u32; 4] = [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];

#[must_use]
pub fn is_dds(data: &[u8]) -> bool {
    data.starts_with(&DDS_MAGIC)
}

fn tex_format(dds: &[u8]) -> Result<(u8, Option<u64>), WadError> {
    let pixels = read_u32(dds, 80);
    if pixels & PIXELS_FOURCC != 0 {
        return match dds.get(84..88) {
            Some(b"DXT1") => Ok((TEX_DXT1, Some(8))),
            Some(b"DXT5") => Ok((TEX_DXT5, Some(16))),
            other => Err(WadError::UnsupportedTexture(format!(
                "DDS compression {}",
                other.unwrap_or_default().escape_ascii()
            ))),
        };
    }
    let bits = read_u32(dds, 88);
    let masks = [92, 96, 100, 104].map(|at| read_u32(dds, at));
    let bgra = PIXELS_RGB | PIXELS_ALPHA;
    if pixels & bgra == bgra && bits == 32 && masks == BGRA_MASKS {
        return Ok((TEX_BGRA8, None));
    }
    Err(WadError::UnsupportedTexture(format!(
        "DDS pixels of {bits} bits with flags {pixels:#x} and masks {masks:08x?}"
    )))
}

pub fn dds_to_tex(dds: &[u8]) -> Result<Vec<u8>, WadError> {
    if !is_dds(dds) || dds.len() < DDS_HEADER {
        return Err(WadError::InvalidTexture("not a DDS file"));
    }
    if read_u32(dds, 112) & (CAPS2_CUBEMAP | CAPS2_VOLUME) != 0 {
        return Err(WadError::UnsupportedTexture(
            "DDS cube map or volume".to_owned(),
        ));
    }
    let (format, block) = tex_format(dds)?;
    let (width, height) = (read_u32(dds, 16), read_u32(dds, 12));
    let (Ok(tex_width), Ok(tex_height)) = (u16::try_from(width), u16::try_from(height)) else {
        return Err(WadError::UnsupportedTexture(format!(
            "DDS of {width}x{height}"
        )));
    };
    if width == 0 || height == 0 || (block.is_some() && (width % 4 != 0 || height % 4 != 0)) {
        return Err(WadError::UnsupportedTexture(format!(
            "DDS of {width}x{height}"
        )));
    }

    let full_chain = width.max(height).ilog2() + 1;
    let chained = full_chain > 1
        && width.is_power_of_two()
        && height.is_power_of_two()
        && read_u32(dds, 28) >= full_chain;
    let levels = |count: u32| -> Option<Vec<&[u8]>> {
        let mut at = DDS_HEADER;
        (0..count)
            .map(|level| {
                let size =
                    dds_level_size(block, 32, (width >> level).max(1), (height >> level).max(1));
                let end = at.checked_add(usize::try_from(size).ok()?)?;
                let level = dds.get(at..end)?;
                at = end;
                Some(level)
            })
            .collect()
    };
    let chain = if chained { levels(full_chain) } else { None };
    let has_mipmaps = chain.is_some();
    let chain = chain
        .or_else(|| levels(1))
        .ok_or(WadError::InvalidTexture("DDS body smaller than its image"))?;

    let mut tex = Vec::with_capacity(TEX_HEADER + chain.iter().map(|l| l.len()).sum::<usize>());
    tex.extend_from_slice(&TEX_MAGIC);
    tex.extend_from_slice(&tex_width.to_le_bytes());
    tex.extend_from_slice(&tex_height.to_le_bytes());
    tex.extend_from_slice(&[1, format, 0, u8::from(has_mipmaps)]);
    for level in chain.iter().rev() {
        tex.extend_from_slice(level);
    }
    Ok(tex)
}

#[cfg(test)]
mod tests;
