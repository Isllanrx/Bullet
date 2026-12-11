use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct TocEntry {
    pub bytes: [u8; 32],
}

#[derive(Debug, Clone)]
pub struct SlotBackup {
    pub data_offset: u64,
    pub toc_offset: u64,
    pub toc_entry: TocEntry,
    pub original_data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct SlotPatch {
    pub mod_hash: u64,
    pub toc_offset: u64,
    pub data_offset: u64,
    pub stored_len: u32,
    pub uncompressed_len: u32,
    pub checksum: u64,
    pub payload: Vec<u8>,
    pub backup: SlotBackup,
}

#[derive(Debug, Default)]
pub struct WadAlignPatch {
    pub key: u64,
    pub wads: HashMap<PathBuf, Vec<SlotPatch>>,
}

impl WadAlignPatch {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.wads.values().all(|v| v.is_empty())
    }

    #[must_use]
    pub fn slot_count(&self) -> usize {
        self.wads.values().map(|v| v.len()).sum()
    }
}
