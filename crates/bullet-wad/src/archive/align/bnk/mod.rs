use super::chunk::{AlignError, align_zstd_chunk};
use super::constructions::solve_xxh3_64_at_block;
use std::ops::Range;
use xxhash_rust::xxh3::xxh3_64;

const BKHD_MAGIC: &[u8; 4] = b"BKHD";
const HIRC_MAGIC: &[u8; 4] = b"HIRC";
const DATA_MAGIC: &[u8; 4] = b"DATA";
const MEDIA_ALIGNMENT: usize = 16;
const RAW_ROOM: usize = 2048;

#[must_use]
pub fn is_bnk(data: &[u8]) -> bool {
    data.len() >= 16 && &data[..4] == BKHD_MAGIC
}

#[must_use]
pub fn same_empty_bank(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || !(16..=64).contains(&a.len()) {
        return false;
    }
    if &a[..4] != BKHD_MAGIC || &b[..4] != BKHD_MAGIC {
        return false;
    }
    let size = read_u32(a, 4) as usize;
    size + 8 == a.len() && a[4..16] == b[4..16]
}

#[must_use]
pub fn raw_slot_takes(data: &[u8], usz: usize) -> bool {
    let unsafe_magic = matches!(
        data.get(..4),
        Some(b"PROP" | b"PTCH" | b"BKHD" | b"TEX\0" | b"DDS ")
    );
    !unsafe_magic && data.len().saturating_add(RAW_ROOM) <= usz
}

#[must_use]
pub fn wwise_hash(stem: &str) -> u32 {
    let mut hash: u32 = 2_166_136_261;
    for byte in stem.bytes() {
        hash = hash.wrapping_mul(16_777_619) ^ u32::from(byte.to_ascii_lowercase());
    }
    hash
}

#[must_use]
pub fn bank_stem(path: &str) -> &str {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

pub fn bkhd_end(raw_bnk: &[u8]) -> Result<usize, AlignError> {
    if !is_bnk(raw_bnk) {
        return Err(AlignError::InvalidBank("missing BKHD header"));
    }
    let bkhd_size = read_u32(raw_bnk, 4) as usize;
    let end = 8usize
        .checked_add(bkhd_size)
        .ok_or(AlignError::InvalidBank("BKHD size overflow"))?;
    if end > raw_bnk.len() {
        return Err(AlignError::InvalidBank("BKHD extends past end of bank"));
    }
    Ok(end)
}

#[must_use]
pub fn can_host_bnk_raw(raw_len: usize, header_end: usize, csz: usize) -> bool {
    let Some(need) = csz.checked_sub(raw_len) else {
        return false;
    };
    if csz <= 1024 {
        return false;
    }
    let block = header_end.div_ceil(1024);
    let nb_blocks = (csz - 1) / 1024;
    let Some(block_end) = block.checked_add(1).and_then(|b| b.checked_mul(1024)) else {
        return false;
    };
    let Some(pad_end) = header_end.checked_add(need) else {
        return false;
    };
    block < nb_blocks && block_end <= pad_end
}

fn data_payload(bnk: &[u8], mut at: usize) -> Result<Option<Range<usize>>, AlignError> {
    while let Some(header) = bnk.get(at..at.saturating_add(8)) {
        let start = at + 8;
        let end = start
            .checked_add(read_u32(header, 4) as usize)
            .filter(|&end| end <= bnk.len());
        if &header[..4] == DATA_MAGIC {
            return end
                .map(|end| Some(start..end))
                .ok_or(AlignError::InvalidBank(
                    "DATA section extends past end of bank",
                ));
        }
        let Some(end) = end else {
            break;
        };
        at = end;
    }
    Ok(None)
}

fn bkhd_padding(data: Option<&Range<usize>>, need: usize) -> usize {
    let Some(data) = data else {
        return need;
    };
    let short = (MEDIA_ALIGNMENT - data.start % MEDIA_ALIGNMENT) % MEDIA_ALIGNMENT;
    need.checked_sub(short)
        .map_or(need, |spare| need - spare % MEDIA_ALIGNMENT)
}

pub fn pad_bnk_exact(raw_bnk: &[u8], target_size: usize) -> Result<Vec<u8>, AlignError> {
    let end = bkhd_end(raw_bnk)?;
    if target_size < raw_bnk.len() {
        return Err(AlignError::UncompressedTooLarge {
            payload: raw_bnk.len(),
            usz: target_size,
        });
    }
    if target_size == raw_bnk.len() {
        return Ok(raw_bnk.to_vec());
    }
    let need = target_size - raw_bnk.len();
    let data = data_payload(raw_bnk, end)?;
    let pad = bkhd_padding(data.as_ref(), need);
    let new_bkhd_size = u32::try_from((end - 8) + pad)
        .map_err(|_| AlignError::InvalidBank("padded BKHD size exceeds u32"))?;
    let mut out = Vec::with_capacity(target_size);
    out.extend_from_slice(BKHD_MAGIC);
    out.extend_from_slice(&new_bkhd_size.to_le_bytes());
    out.extend_from_slice(&raw_bnk[8..end]);
    out.resize(end + pad, 0);
    match data.filter(|_| pad < need) {
        Some(data) => {
            let tail = need - pad;
            let size = u32::try_from(data.len() + tail)
                .map_err(|_| AlignError::InvalidBank("padded DATA size exceeds u32"))?;
            out.extend_from_slice(&raw_bnk[end..data.start - 4]);
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&raw_bnk[data.clone()]);
            out.resize(out.len() + tail, 0);
            out.extend_from_slice(&raw_bnk[data.end..]);
        }
        None => out.extend_from_slice(&raw_bnk[end..]),
    }
    Ok(out)
}

pub fn retarget_bnk_id(raw_bnk: &[u8], target_path: &str) -> Result<Vec<u8>, AlignError> {
    let end = bkhd_end(raw_bnk)?;
    let old_id = read_u32(raw_bnk, 12);
    let new_id = wwise_hash(bank_stem(target_path));
    if new_id == old_id {
        return Ok(raw_bnk.to_vec());
    }
    let mut out = raw_bnk.to_vec();
    out[12..16].copy_from_slice(&new_id.to_le_bytes());
    retarget_play_actions(&mut out, end, old_id, new_id);
    Ok(out)
}

fn retarget_play_actions(bnk: &mut [u8], bkhd_end: usize, old_id: u32, new_id: u32) {
    let old_le = old_id.to_le_bytes();
    let new_le = new_id.to_le_bytes();
    let mut q = bkhd_end;
    while q.saturating_add(8) <= bnk.len() {
        let sec_len = read_u32(bnk, q + 4) as usize;
        let Some(sec_end) = q.checked_add(8).and_then(|s| s.checked_add(sec_len)) else {
            break;
        };
        if sec_end > bnk.len() {
            break;
        }
        if &bnk[q..q + 4] == HIRC_MAGIC && sec_len >= 4 {
            let count = read_u32(bnk, q + 8);
            let mut pos = q + 12;
            for _ in 0..count {
                if pos.saturating_add(5) > sec_end {
                    break;
                }
                let obj_type = bnk[pos];
                let body_size = read_u32(bnk, pos + 1) as usize;
                let body = pos + 5;
                let Some(next) = body.checked_add(body_size) else {
                    break;
                };
                if next > sec_end {
                    break;
                }
                if obj_type == 3
                    && body_size >= 14
                    && bnk[body + 4..body + 6] == [0x03, 0x04]
                    && bnk[next - 8..next - 4] == old_le
                {
                    bnk[next - 8..next - 4].copy_from_slice(&new_le);
                }
                pos = next;
            }
        }
        q = sec_end;
    }
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_bnk_zstd(
    raw_bnk: &[u8],
    target_path: Option<&str>,
    csz: usize,
    usz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
    let retargeted = match target_path {
        Some(path) => retarget_bnk_id(raw_bnk, path)?,
        None => raw_bnk.to_vec(),
    };
    let padded = pad_bnk_exact(&retargeted, usz)?;
    align_zstd_chunk(&padded, csz, usz, checksum)
}

#[must_use = "the aligned chunk must be written into the slot"]
pub fn align_bnk_raw(
    raw_bnk: &[u8],
    target_path: Option<&str>,
    csz: usize,
    checksum: u64,
) -> Result<Vec<u8>, AlignError> {
    let retargeted = match target_path {
        Some(path) => retarget_bnk_id(raw_bnk, path)?,
        None => raw_bnk.to_vec(),
    };
    let end = bkhd_end(&retargeted)?;
    if !can_host_bnk_raw(retargeted.len(), end, csz) {
        return Err(AlignError::RawTooLarge {
            data: retargeted.len(),
            csz,
        });
    }
    let block = end.div_ceil(1024);
    let padded = pad_bnk_exact(&retargeted, csz)?;
    let padded_end = bkhd_end(&padded)?;
    let aligned = solve_xxh3_64_at_block(&padded, checksum, block).map_err(AlignError::Solve)?;
    let got = xxh3_64(&aligned);
    if got != checksum {
        return Err(AlignError::HashMismatch {
            got,
            want: checksum,
        });
    }
    if aligned[..end] != padded[..end] || aligned[padded_end..] != padded[padded_end..] {
        return Err(AlignError::DecodeMismatch);
    }
    Ok(aligned)
}

fn read_u32(buf: &[u8], offset: usize) -> u32 {
    match buf.get(offset..offset + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

#[cfg(test)]
mod tests;
