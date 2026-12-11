use crate::error::InjectError;
use bullet_wad::wad::{WAD_ENTRY_SIZE, WAD_HEADER_SIZE};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tracing::debug;

pub const SKIPPABLE_FRAME_HEADER: usize = 8;
pub const SKIPPABLE_PAYLOAD: usize = 32;
pub const SKIPPABLE_TOTAL: usize = SKIPPABLE_FRAME_HEADER + SKIPPABLE_PAYLOAD;

const MIN_HOST_CAPACITY: usize = SKIPPABLE_TOTAL + 512;

#[derive(Debug, Clone)]
pub struct HostSlot {
    pub wad_path: PathBuf,
    pub path_hash: u64,
    pub toc_offset: u64,
    pub data_offset: u64,
    pub capacity: usize,
    pub original_stored: usize,
}

pub type HostIndex = HashMap<String, Vec<HostSlot>>;

fn skippable_magic(prefix: &[u8; 4]) -> bool {
    let m = u32::from_le_bytes(*prefix);
    (0x184D_2A50..=0x184D_2A5F).contains(&m)
}

fn u32_le(chunk: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([chunk[at], chunk[at + 1], chunk[at + 2], chunk[at + 3]])
}

pub fn scan_wad(wad_path: &Path) -> Result<Vec<HostSlot>, InjectError> {
    let io = |e: std::io::Error| InjectError::Io(e);
    let mut file = std::fs::File::open(wad_path).map_err(io)?;
    let file_len = file.metadata().map_err(io)?.len() as usize;

    if file_len < WAD_HEADER_SIZE {
        return Ok(Vec::new());
    }

    let mut header = [0u8; WAD_HEADER_SIZE];
    file.read_exact(&mut header).map_err(io)?;

    if &header[0..2] != b"RW" || header[2] != 3 {
        return Ok(Vec::new());
    }

    let entry_count = u32_le(&header, 268) as usize;
    let toc_size = entry_count.saturating_mul(WAD_ENTRY_SIZE);
    if WAD_HEADER_SIZE.saturating_add(toc_size) > file_len {
        return Ok(Vec::new());
    }

    let mut toc = vec![0u8; toc_size];
    file.read_exact(&mut toc).map_err(io)?;

    let mut slots = Vec::new();
    for (i, chunk) in toc.chunks_exact(WAD_ENTRY_SIZE).enumerate() {
        let path_hash = u64::from_le_bytes([
            chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
        ]);
        let data_offset = u32_le(chunk, 8) as u64;
        let stored = u32_le(chunk, 12) as usize;
        let subchunk_flags = chunk[20];
        let subchunk_count = (subchunk_flags >> 4) & 0x0F;
        let kind = subchunk_flags & 0x0F;

        if stored < MIN_HOST_CAPACITY || subchunk_count != 0 || kind == 0 {
            continue;
        }
        if data_offset as usize + stored > file_len {
            continue;
        }

        file.seek(SeekFrom::Start(data_offset)).map_err(io)?;
        let mut prefix = [0u8; 4];
        if file.read_exact(&mut prefix).is_ok() && skippable_magic(&prefix) {
            continue;
        }

        slots.push(HostSlot {
            wad_path: wad_path.to_path_buf(),
            path_hash,
            toc_offset: (WAD_HEADER_SIZE + i * WAD_ENTRY_SIZE) as u64,
            data_offset,
            capacity: stored.saturating_sub(SKIPPABLE_TOTAL),
            original_stored: stored,
        });
    }

    slots.sort_by_key(|s| std::cmp::Reverse(s.capacity));
    debug!(
        wad = %wad_path.display(),
        slots = slots.len(),
        "WAD scanned for host slots"
    );
    Ok(slots)
}

pub fn build(game_dir: &Path) -> Result<HostIndex, InjectError> {
    let game = crate::build::overlay_builder::get_or_index_game(game_dir)?;
    let mut index = HostIndex::new();

    for (name, game_wad) in game.iter() {
        let slots = scan_wad(&game_wad.path)?;
        if !slots.is_empty() {
            index.insert(name.clone(), slots);
        }
    }

    debug!(
        wads = index.len(),
        total_slots = index.values().map(|v| v.len()).sum::<usize>(),
        "Host index built"
    );
    Ok(index)
}
