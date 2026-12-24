use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{BufReader, BufWriter, Error, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use xxhash_rust::xxh3::Xxh3;

use crate::build::wadalign::patch::{SlotPatch, WadAlignPatch};
use crate::build::wadalign::write::PAGE_BYTES;

const MAGIC: &[u8; 8] = b"BKPL0001";
const BUFFER_BYTES: usize = 1 << 20;
const HEADER_BYTES: u64 = 8 + 16 + 8 + 4;
const TRAILER_BYTES: u64 = 8;
const WAD_MIN_BYTES: u64 = 8;
const RESERVED_ITEMS: usize = 1024;
const SLOT_MIN_BYTES: u64 = 24;

struct Hashed<W> {
    inner: W,
    hasher: Xxh3,
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(bytes)?;
        self.hasher.update(bytes.get(..written).unwrap_or(bytes));
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn unfit(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_owned())
}

fn count(len: usize) -> std::io::Result<u32> {
    u32::try_from(len).map_err(|_| unfit("a plan section is too large to keep"))
}

fn frame(bytes: &[u8]) -> std::io::Result<u16> {
    u16::try_from(bytes.len()).map_err(|_| unfit("a slot's page frame is longer than a page"))
}

fn write_slot(out: &mut impl Write, slot: &SlotPatch) -> std::io::Result<()> {
    if slot.chunk.len() != slot.original.len() {
        return Err(unfit(
            "a slot's original bytes and new bytes differ in length",
        ));
    }
    out.write_all(&slot.data_offset.to_le_bytes())?;
    out.write_all(&slot.checksum.to_le_bytes())?;
    out.write_all(&count(slot.chunk.len())?.to_le_bytes())?;
    out.write_all(&frame(&slot.lead)?.to_le_bytes())?;
    out.write_all(&frame(&slot.tail)?.to_le_bytes())?;
    out.write_all(&slot.chunk)?;
    out.write_all(&slot.original)?;
    out.write_all(&slot.lead)?;
    out.write_all(&slot.tail)
}

pub(super) fn write_plan(file: File, key: u128, patch: &WadAlignPatch) -> std::io::Result<()> {
    let mut out = Hashed {
        inner: BufWriter::with_capacity(BUFFER_BYTES, file),
        hasher: Xxh3::new(),
    };
    out.write_all(MAGIC)?;
    out.write_all(&key.to_le_bytes())?;
    out.write_all(&patch.key.to_le_bytes())?;
    let mut wads: Vec<(&PathBuf, &Vec<SlotPatch>)> = patch.wads.iter().collect();
    wads.sort_by_key(|(path, _)| *path);
    out.write_all(&count(wads.len())?.to_le_bytes())?;
    for (path, slots) in wads {
        let path = path
            .to_str()
            .ok_or_else(|| unfit("a game file path is not valid UTF-8"))?;
        out.write_all(&count(path.len())?.to_le_bytes())?;
        out.write_all(path.as_bytes())?;
        out.write_all(&count(slots.len())?.to_le_bytes())?;
        for slot in slots {
            write_slot(&mut out, slot)?;
        }
    }
    let digest = out.hasher.digest();
    out.inner.write_all(&digest.to_le_bytes())?;
    out.inner.flush()
}

struct Source {
    inner: BufReader<File>,
    hasher: Xxh3,
    left: u64,
}

impl Source {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), String> {
        let len = out.len() as u64;
        if len > self.left {
            return Err("the file ends inside a record".to_owned());
        }
        self.inner
            .read_exact(out)
            .map_err(|e| format!("the file could not be read: {e}"))?;
        self.hasher.update(out);
        self.left -= len;
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut out = [0u8; N];
        self.fill(&mut out)?;
        Ok(out)
    }

    fn bytes(&mut self, len: usize) -> Result<Vec<u8>, String> {
        if len as u64 > self.left {
            return Err("the file ends inside a record".to_owned());
        }
        let mut out = vec![0u8; len];
        self.fill(&mut out)?;
        Ok(out)
    }
}

pub(super) fn encoded_len(patch: &WadAlignPatch) -> u64 {
    let len = |bytes: usize| u64::try_from(bytes).unwrap_or(u64::MAX);
    let wads = patch.wads.iter().map(|(path, slots)| {
        let slots = slots.iter().map(|slot| {
            let bytes = slot.chunk.len() + slot.original.len() + slot.lead.len() + slot.tail.len();
            SLOT_MIN_BYTES + len(bytes)
        });
        WAD_MIN_BYTES + len(path.as_os_str().len()) + slots.sum::<u64>()
    });
    HEADER_BYTES + TRAILER_BYTES + wads.sum::<u64>()
}

fn lowered(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

fn inside_game(path: &Path, game_dir: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    let same_folder = game_dir.components().all(|folder| {
        parts
            .next()
            .is_some_and(|part| lowered(part.as_os_str()) == lowered(folder.as_os_str()))
    });
    let relative = parts.as_path();
    let archive = lowered(relative.as_os_str()).ends_with(".wad.client");
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    (same_folder && plain && archive).then(|| game_dir.join(relative))
}

fn read_slot(source: &mut Source, floor: u64) -> Result<SlotPatch, String> {
    let data_offset = u64::from_le_bytes(source.array()?);
    let checksum = u64::from_le_bytes(source.array()?);
    let len = u32::from_le_bytes(source.array()?) as usize;
    let lead = usize::from(u16::from_le_bytes(source.array()?));
    let tail = usize::from(u16::from_le_bytes(source.array()?));
    let end = data_offset
        .checked_add(len as u64)
        .ok_or("a slot ends past the largest file offset")?;
    if data_offset < floor {
        return Err("slots overlap or are out of order".to_owned());
    }
    let before = data_offset % PAGE_BYTES;
    let after = (PAGE_BYTES - end % PAGE_BYTES) % PAGE_BYTES;
    if lead as u64 > before || tail as u64 > after {
        return Err("a slot's page frame crosses a page boundary".to_owned());
    }
    let needed = (len as u64)
        .saturating_mul(2)
        .saturating_add(lead as u64)
        .saturating_add(tail as u64);
    if needed > source.left {
        return Err("the file ends inside a slot".to_owned());
    }
    Ok(SlotPatch {
        data_offset,
        checksum,
        chunk: source.bytes(len)?,
        original: source.bytes(len)?,
        lead: source.bytes(lead)?,
        tail: source.bytes(tail)?,
    })
}

fn read_wad(source: &mut Source, game_dir: &Path) -> Result<(PathBuf, Vec<SlotPatch>), String> {
    let path_len = u32::from_le_bytes(source.array()?) as usize;
    let path = String::from_utf8(source.bytes(path_len)?)
        .map(PathBuf::from)
        .map_err(|_| "a game file path is not valid UTF-8".to_owned())?;
    let Some(path) = inside_game(&path, game_dir) else {
        return Err(format!(
            "'{}' is not a game archive under this game folder",
            path.display()
        ));
    };
    let slot_count = u32::from_le_bytes(source.array()?);
    if u64::from(slot_count).saturating_mul(SLOT_MIN_BYTES) > source.left {
        return Err("the slot count does not fit the file".to_owned());
    }
    let mut slots = Vec::with_capacity((slot_count as usize).min(RESERVED_ITEMS));
    let mut floor = 0u64;
    for _ in 0..slot_count {
        let slot = read_slot(source, floor)?;
        floor = slot.data_offset.saturating_add(slot.chunk.len() as u64);
        slots.push(slot);
    }
    Ok((path, slots))
}

pub(super) fn read_plan(path: &Path, key: u128, game_dir: &Path) -> Result<WadAlignPatch, String> {
    let file = File::open(path).map_err(|e| format!("the file could not be opened: {e}"))?;
    let len = file
        .metadata()
        .map_err(|e| format!("the file size is unknown: {e}"))?
        .len();
    let body = len
        .checked_sub(TRAILER_BYTES)
        .filter(|body| *body >= HEADER_BYTES)
        .ok_or("the file is shorter than a plan header")?;
    let mut source = Source {
        inner: BufReader::with_capacity(BUFFER_BYTES, file),
        hasher: Xxh3::new(),
        left: body,
    };
    if source.array::<8>()? != *MAGIC {
        return Err("not a kept plan of this format".to_owned());
    }
    if u128::from_le_bytes(source.array()?) != key {
        return Err("kept for other mods or another game version".to_owned());
    }
    let patch_key = u64::from_le_bytes(source.array()?);
    let wad_count = u32::from_le_bytes(source.array()?);
    if u64::from(wad_count).saturating_mul(WAD_MIN_BYTES) > source.left {
        return Err("the game file count does not fit the file".to_owned());
    }
    let mut wads = HashMap::with_capacity((wad_count as usize).min(RESERVED_ITEMS));
    for _ in 0..wad_count {
        let (wad, slots) = read_wad(&mut source, game_dir)?;
        if wads.insert(wad, slots).is_some() {
            return Err("a game file is listed twice".to_owned());
        }
    }
    if source.left != 0 {
        return Err("bytes are left after the last record".to_owned());
    }
    let digest = source.hasher.digest();
    let mut trailer = [0u8; 8];
    source
        .inner
        .read_exact(&mut trailer)
        .map_err(|e| format!("the content hash could not be read: {e}"))?;
    if u64::from_le_bytes(trailer) != digest {
        return Err("the content hash does not match".to_owned());
    }
    Ok(WadAlignPatch {
        key: patch_key,
        wads,
    })
}
