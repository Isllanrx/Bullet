use std::collections::BTreeSet;
use std::io::Read;

use bullet_wad::wad::CompressionType;
use bullet_wad::writer::{Payload, WriterEntry};

const GEOMETRY_MAGIC: &[u8; 4] = b"OEGM";
const MAP_PREFIX: &[u8] = b"maps/";
const MAX_NAME: usize = 1024;

pub(super) fn is_geometry(entry: &WriterEntry) -> bool {
    let Payload::Memory(stored) = &entry.payload else {
        return false;
    };
    match CompressionType::from_type_byte(entry.kind) {
        Ok(CompressionType::Raw) => stored.starts_with(GEOMETRY_MAGIC),
        Ok(CompressionType::Zstd) => {
            let mut head = [0u8; 4];
            zstd::Decoder::new(&stored[..])
                .and_then(|mut decoder| decoder.read_exact(&mut head))
                .is_ok()
                && &head == GEOMETRY_MAGIC
        }
        _ => false,
    }
}

pub(super) fn map_names<const LENGTH_BYTES: usize>(data: &[u8]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let end = data.len().saturating_sub(MAP_PREFIX.len());
    for start in LENGTH_BYTES..end {
        if data[start] | 0x20 != b'm'
            || !data[start..start + MAP_PREFIX.len()].eq_ignore_ascii_case(MAP_PREFIX)
        {
            continue;
        }
        let len = data[start - LENGTH_BYTES..start]
            .iter()
            .rev()
            .fold(0usize, |len, byte| len << 8 | usize::from(*byte));
        if len > MAX_NAME {
            continue;
        }
        if let Some(name) = data.get(start..start + len) {
            if name.iter().all(|byte| (b' '..=b'~').contains(byte)) {
                names.insert(String::from_utf8_lossy(name).into_owned());
            }
        }
    }
    names
}
