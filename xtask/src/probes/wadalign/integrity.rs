use bullet_inject::wadalign::WadAlignPatch;
use bullet_wad::align::bkhd_end;
use bullet_wad::prop::parse_prop_file;
use bullet_wad::{CompressionType, WadFile};
use std::collections::HashMap;
use std::path::Path;

const SKN_MAGIC: [u8; 4] = [0x33, 0x22, 0x11, 0x00];
const SKL_LEGACY_MAGIC: [u8; 4] = [0x74, 0x27, 0x00, 0x00];
const SKL_NEW_MAGIC: [u8; 8] = *b"r3d2sklt";
const ANM_MAGIC: [u8; 8] = *b"r3d2anmd";
const CANM_MAGIC: [u8; 8] = *b"r3d2canm";
const TEX_MAGIC: [u8; 4] = *b"TEX\0";
const DDS_MAGIC: [u8; 4] = *b"DDS ";
const BKHD_MAGIC: [u8; 4] = *b"BKHD";
const MAPGEO_MAGIC: [u8; 4] = *b"OEGM";
const SCB_MAGIC: [u8; 8] = *b"r3d2Mesh";

pub fn verify_payload_integrity(label: &str, data: &[u8]) -> Result<(), String> {
    if data.is_empty() {
        return Err(format!("{label}: empty payload"));
    }
    if data.starts_with(b"PROP") {
        parse_prop_file(data).map_err(|e| format!("{label}: invalid PROP BIN ({e})"))?;
        return Ok(());
    }
    if data.starts_with(&SKN_MAGIC) {
        return verify_skn(label, data);
    }
    if data.starts_with(&SKL_NEW_MAGIC) || data.starts_with(&SKL_LEGACY_MAGIC) {
        if data.len() < 32 {
            return Err(format!("{label}: truncated SKL ({} B)", data.len()));
        }
        return Ok(());
    }
    if data.starts_with(&ANM_MAGIC) || data.starts_with(&CANM_MAGIC) {
        if data.len() < 24 {
            return Err(format!("{label}: truncated ANM ({} B)", data.len()));
        }
        return Ok(());
    }
    if data.starts_with(&TEX_MAGIC) {
        let info =
            bullet_wad::tex_info(data).ok_or_else(|| format!("{label}: invalid TEX header"))?;
        if info.width == 0 || info.height == 0 {
            return Err(format!("{label}: zero-dimension TEX"));
        }
        return Ok(());
    }
    if data.starts_with(&DDS_MAGIC) {
        if data.len() < 128 {
            return Err(format!("{label}: truncated DDS header ({} B)", data.len()));
        }
        let h = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
        let w = u32::from_le_bytes([data[16], data[17], data[18], data[19]]);
        if w == 0 || h == 0 {
            return Err(format!("{label}: zero-dimension DDS"));
        }
        return Ok(());
    }
    if data.starts_with(&BKHD_MAGIC) {
        let end = bkhd_end(data).map_err(|e| format!("{label}: invalid BNK ({e})"))?;
        let mut q = end;
        while q + 8 <= data.len() {
            let len =
                u32::from_le_bytes([data[q + 4], data[q + 5], data[q + 6], data[q + 7]]) as usize;
            let Some(next) = q.checked_add(8).and_then(|v| v.checked_add(len)) else {
                return Err(format!("{label}: BNK section size overflow at {q}"));
            };
            if next > data.len() {
                return Err(format!(
                    "{label}: truncated BNK section at {q} (needs {next}, have {})",
                    data.len()
                ));
            }
            q = next;
        }
        return Ok(());
    }
    if data.starts_with(b"r3d2")
        && data
            .get(4..8)
            .is_some_and(|b| !b.iter().all(u8::is_ascii_alphabetic))
    {
        if data.len() < 12 {
            return Err(format!("{label}: truncated WPK ({} B)", data.len()));
        }
        return Ok(());
    }
    if data.starts_with(&MAPGEO_MAGIC) || data.starts_with(&SCB_MAGIC) {
        if data.len() < 16 {
            return Err(format!("{label}: truncated geometry ({} B)", data.len()));
        }
        return Ok(());
    }
    Ok(())
}

fn verify_skn(label: &str, data: &[u8]) -> Result<(), String> {
    if data.len() < 12 {
        return Err(format!("{label}: truncated SKN header"));
    }
    let major = u16::from_le_bytes([data[4], data[5]]);
    if major != 4 {
        return Ok(());
    }
    let submeshes = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    let table_end = 12usize
        .checked_add(
            submeshes
                .checked_mul(80)
                .ok_or_else(|| format!("{label}: SKN submesh overflow"))?,
        )
        .ok_or_else(|| format!("{label}: SKN table overflow"))?;
    if table_end + 60 > data.len() {
        return Err(format!("{label}: truncated SKN table"));
    }
    let idx_count = u32::from_le_bytes([
        data[table_end + 4],
        data[table_end + 5],
        data[table_end + 6],
        data[table_end + 7],
    ]) as usize;
    let vtx_count = u32::from_le_bytes([
        data[table_end + 8],
        data[table_end + 9],
        data[table_end + 10],
        data[table_end + 11],
    ]) as usize;
    let vtx_size = u32::from_le_bytes([
        data[table_end + 12],
        data[table_end + 13],
        data[table_end + 14],
        data[table_end + 15],
    ]) as usize;
    let payload_end = (table_end + 60)
        .checked_add(idx_count.saturating_mul(2))
        .and_then(|v| v.checked_add(vtx_count.saturating_mul(vtx_size)))
        .ok_or_else(|| format!("{label}: SKN buffer overflow"))?;
    if payload_end > data.len() {
        return Err(format!(
            "{label}: SKN buffers exceed payload ({payload_end} > {})",
            data.len()
        ));
    }
    Ok(())
}

pub fn verify_patch_bit_for_bit(game_dir: &Path, patch: &WadAlignPatch) -> Vec<String> {
    let mut errors = Vec::new();
    for (wad_path, slots) in &patch.wads {
        let full = if wad_path.is_absolute() {
            wad_path.clone()
        } else {
            game_dir.join(wad_path)
        };
        let Ok(wad) = WadFile::open_toc_only(&full) else {
            errors.push(format!("{}: cannot open WAD TOC", full.display()));
            continue;
        };
        let by_offset: HashMap<u64, &bullet_wad::wad::WadEntry> =
            wad.toc().map(|e| (e.offset as u64, e)).collect();

        let mut ranges: Vec<(u64, u64)> = Vec::with_capacity(slots.len());
        for sp in slots {
            let label = format!(
                "{}@{}",
                full.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
                sp.data_offset
            );
            let Some(toc_entry) = by_offset.get(&sp.data_offset) else {
                errors.push(format!("{label}: offset not in game WAD TOC"));
                continue;
            };
            if sp.chunk.len() != toc_entry.compressed_size {
                errors.push(format!(
                    "{label}: chunk len {} != TOC csz {}",
                    sp.chunk.len(),
                    toc_entry.compressed_size
                ));
                continue;
            }
            let got_ck = bullet_wad::hash::content_checksum(&sp.chunk);
            if got_ck != toc_entry.checksum {
                errors.push(format!(
                    "{label}: XXH3_64 {got_ck:#018x} != TOC checksum {:#018x}",
                    toc_entry.checksum
                ));
                continue;
            }
            ranges.push((sp.data_offset, sp.data_offset + sp.chunk.len() as u64));
            let decoded = match toc_entry.compression {
                CompressionType::Zstd => match bullet_wad::writer::decode_zstd_bounded(
                    &sp.chunk,
                    toc_entry.uncompressed_size as u64,
                ) {
                    Some(d) => {
                        if d.len() != toc_entry.uncompressed_size {
                            errors.push(format!(
                                "{label}: decoded len {} != TOC usz {}",
                                d.len(),
                                toc_entry.uncompressed_size
                            ));
                            continue;
                        }
                        d
                    }
                    None => {
                        errors.push(format!("{label}: zstd decode failed"));
                        continue;
                    }
                },
                CompressionType::Raw => sp.chunk.clone(),
                other => {
                    errors.push(format!("{label}: unexpected slot kind {other:?}"));
                    continue;
                }
            };
            if let Err(e) = verify_payload_integrity(&label, &decoded) {
                errors.push(e);
            }
        }
        ranges.sort_unstable();
        for pair in ranges.windows(2) {
            if pair[0].1 > pair[1].0 {
                errors.push(format!(
                    "{}: overlapping slot writes [{}, {}) and [{}, {})",
                    full.display(),
                    pair[0].0,
                    pair[0].1,
                    pair[1].0,
                    pair[1].1
                ));
            }
        }
    }
    errors
}
