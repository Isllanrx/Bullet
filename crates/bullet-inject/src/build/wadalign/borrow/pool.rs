use crate::build::wadalign::host_index::HostIndex;
use bullet_wad::CompressionType;
use bullet_wad::align::SlotSpec;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct BorrowSlot {
    pub wad_path: PathBuf,
    pub path_hash: u64,
    pub path: String,
    pub data_offset: u64,
    pub spec: SlotSpec,
}

impl BorrowSlot {
    fn extension(&self) -> Option<&str> {
        self.path.rsplit_once('.').map(|(_, ext)| ext)
    }

    fn can_host(&self, data: &[u8]) -> bool {
        match self.spec.kind {
            CompressionType::Zstd => self.spec.can_host_zstd(data.len()),
            CompressionType::Raw => self.spec.can_host_raw(data.len()),
            _ => false,
        }
    }
}

#[derive(Debug, Default)]
pub struct CandidatePool {
    slots: Vec<BorrowSlot>,
}

impl CandidatePool {
    pub fn from_index(hosts: &HostIndex, paths: &HashMap<u64, String>) -> Self {
        let mut slots = Vec::new();
        for host_slots in hosts.values() {
            for slot in host_slots {
                if slot.shared {
                    continue;
                }
                if !matches!(slot.spec.kind, CompressionType::Zstd | CompressionType::Raw) {
                    continue;
                }
                let Some(path) = paths.get(&slot.path_hash) else {
                    continue;
                };
                slots.push(BorrowSlot {
                    wad_path: slot.wad_path.clone(),
                    path_hash: slot.path_hash,
                    path: path.clone(),
                    data_offset: slot.data_offset,
                    spec: slot.spec.clone(),
                });
            }
        }
        slots.sort_by_key(|s| (s.spec.csz, s.path_hash, s.data_offset));
        Self { slots }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn take_host(&mut self, data: &[u8], prefer_ext: Option<&str>) -> Option<BorrowSlot> {
        if let Some(ext) = prefer_ext {
            if let Some(index) = self
                .slots
                .iter()
                .position(|s| s.can_host(data) && s.extension() == Some(ext))
            {
                return Some(self.slots.remove(index));
            }
        }
        let index = self.slots.iter().position(|s| s.can_host(data))?;
        Some(self.slots.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::wadalign::host_index::HostSlot;

    fn spec(csz: usize, usz: usize, kind: CompressionType) -> SlotSpec {
        SlotSpec {
            csz,
            usz,
            checksum: 0,
            kind,
        }
    }

    fn host(path_hash: u64, shared: bool, spec: SlotSpec) -> HostSlot {
        HostSlot {
            wad_path: PathBuf::from("Global.wad.client"),
            path_hash,
            data_offset: path_hash,
            spec,
            shared,
        }
    }

    fn index(slots: Vec<HostSlot>) -> HostIndex {
        let mut index = HostIndex::new();
        index.insert("Global".to_string(), slots);
        index
    }

    #[test]
    fn pool_excludes_shared_and_pathless_slots() {
        let slots = vec![
            host(1, false, spec(4096, 65536, CompressionType::Zstd)),
            host(2, true, spec(4096, 65536, CompressionType::Zstd)),
            host(3, false, spec(4096, 65536, CompressionType::Zstd)),
        ];
        let mut paths = HashMap::new();
        paths.insert(1u64, "data/a.tex".to_string());
        paths.insert(2u64, "data/b.tex".to_string());
        let pool = CandidatePool::from_index(&index(slots), &paths);
        assert_eq!(pool.len(), 1);
    }

    #[test]
    fn take_host_prefers_extension_then_smallest() {
        let slots = vec![
            host(1, false, spec(8192, 262144, CompressionType::Zstd)),
            host(2, false, spec(4096, 262144, CompressionType::Zstd)),
        ];
        let mut paths = HashMap::new();
        paths.insert(1u64, "data/model.dds".to_string());
        paths.insert(2u64, "data/other.bin".to_string());
        let mut pool = CandidatePool::from_index(&index(slots), &paths);
        let data = vec![7u8; 1024];
        let picked = pool.take_host(&data, Some("dds")).expect("dds host");
        assert_eq!(picked.path, "data/model.dds");
        assert_eq!(pool.len(), 1);
    }

    #[test]
    fn take_host_returns_none_when_nothing_fits() {
        let slots = vec![host(1, false, spec(64, 128, CompressionType::Zstd))];
        let mut paths = HashMap::new();
        paths.insert(1u64, "data/a.tex".to_string());
        let mut pool = CandidatePool::from_index(&index(slots), &paths);
        let data = vec![9u8; 1_000_000];
        assert!(pool.take_host(&data, None).is_none());
    }
}
