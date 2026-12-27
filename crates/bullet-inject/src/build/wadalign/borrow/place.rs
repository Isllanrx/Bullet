use super::super::plan::{ModEntry, Placement};
use super::super::stats::{self, entry_name};
use super::assign::{Item, Refusal, host_items};
use super::banks::{host_bank, is_bank};
use super::pool::{BorrowSlot, CandidatePool};
use bullet_wad::error::WadError;
use bullet_wad::hash::content_checksum;
use bullet_wad::prop::is_prop;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{debug, warn};

const TEX_SIGNATURE: &[u8; 4] = b"TEX\0";
const DDS_SIGNATURE: &[u8; 4] = b"DDS ";
const SCB_SIGNATURE: &[u8] = b"r3d2Mesh";
const MESH_SIGNATURES: [&[u8]; 4] = [
    &[0x33, 0x22, 0x11, 0x00],
    &[0x74, 0x27, 0x00, 0x00],
    b"r3d2sklt",
    SCB_SIGNATURE,
];
const ANIMATION_SIGNATURES: [&[u8]; 2] = [b"r3d2anmd", b"r3d2canm"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorrowTarget {
    pub path_hash: u64,
    pub path: Option<String>,
}

pub type Redirects = HashMap<u64, BorrowTarget>;

#[derive(Debug, Default)]
pub struct BorrowOutcome {
    pub placements: Vec<(u64, Placement)>,
    pub redirects: Redirects,
    pub skipped: Vec<String>,
    pub refused: HashMap<u64, Refusal>,
    pub lowered: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Bin,
    Mesh,
    Animation,
    Texture,
    Other,
}

struct Content<'a> {
    entries: Vec<&'a ModEntry>,
    raw: Vec<u8>,
    payload: Vec<u8>,
}

#[must_use]
pub fn links_borrowed_files(wad: &Path) -> bool {
    !wad.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().starts_with("ui."))
}

pub fn is_texture(payload: &[u8]) -> bool {
    payload.starts_with(TEX_SIGNATURE) || payload.starts_with(DDS_SIGNATURE)
}

fn rank(payload: &[u8]) -> Rank {
    let starts_with_any = |signatures: &[&[u8]]| signatures.iter().any(|s| payload.starts_with(s));
    if is_prop(payload) {
        Rank::Bin
    } else if starts_with_any(&MESH_SIGNATURES) {
        Rank::Mesh
    } else if starts_with_any(&ANIMATION_SIGNATURES) {
        Rank::Animation
    } else if is_texture(payload) {
        Rank::Texture
    } else {
        Rank::Other
    }
}

fn hostable_payload(raw: &[u8]) -> Result<Vec<u8>, WadError> {
    if raw.starts_with(TEX_SIGNATURE) {
        return bullet_wad::tex_to_dds(raw);
    }
    if bullet_wad::is_sco(raw) {
        return bullet_wad::sco_to_scb(raw);
    }
    Ok(raw.to_vec())
}

fn donor_extension<'a>(content: &'a Content<'_>) -> Option<&'a str> {
    if content.payload.starts_with(SCB_SIGNATURE) {
        return Some("scb");
    }
    extension(&content.entries[0].path)
}

impl BorrowOutcome {
    fn refuse(&mut self, entry: &ModEntry, refusal: Refusal) {
        self.skipped.push(entry_name(entry));
        self.refused.insert(entry.hash, refusal);
    }

    fn record(
        &mut self,
        content: &Content<'_>,
        hosted: Result<(Placement, BorrowTarget), Refusal>,
    ) {
        let (placement, target) = match hosted {
            Ok(hosted) => hosted,
            Err(refusal) => {
                for entry in &content.entries {
                    self.refuse(entry, refusal);
                }
                return;
            }
        };
        for entry in &content.entries {
            self.redirects.insert(entry.hash, target.clone());
        }
        self.placements.push((content.entries[0].hash, placement));
    }

    pub fn extend(&mut self, other: Self) {
        self.placements.extend(other.placements);
        self.redirects.extend(other.redirects);
        self.skipped.extend(other.skipped);
        self.refused.extend(other.refused);
        self.lowered += other.lowered;
    }
}

fn borrowed((slot, chunk): (BorrowSlot, Vec<u8>)) -> (Placement, BorrowTarget) {
    let target = BorrowTarget {
        path_hash: slot.path_hash,
        path: slot.path.clone(),
    };
    (slot.placement(chunk), target)
}

fn host_smaller(
    pool: &mut CandidatePool,
    content: &Content<'_>,
    dummy_index: u32,
    cancel: &AtomicBool,
) -> Option<(BorrowSlot, Vec<u8>)> {
    if cancel.load(Ordering::Relaxed) || !is_texture(&content.raw) {
        return None;
    }
    for (smaller, width, height) in bullet_wad::smaller_textures(&content.raw) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let item = Item {
            payload: &smaller,
            ext: Some("dds"),
            dummy_index,
        };
        if let Some(Ok(hosted)) = host_items(pool, &[item], cancel).pop() {
            debug!(
                path = %entry_name(content.entries[0]),
                width,
                height,
                "Oversized texture hosted at lower mipmap resolution"
            );
            return Some(hosted);
        }
    }
    None
}

fn unique_contents<'a>(
    entries: &[&'a ModEntry],
    cancel: &AtomicBool,
    outcome: &mut BorrowOutcome,
) -> Vec<Content<'a>> {
    let mut contents: Vec<Content<'a>> = Vec::new();
    let mut known: HashMap<(u64, usize), usize> = HashMap::new();
    for &entry in entries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let raw = entry
            .game_wad
            .as_deref()
            .filter(|wad| links_borrowed_files(wad))
            .and_then(|_| entry.payload());
        let Some(raw) = raw else {
            outcome.refuse(entry, Refusal::NoFit);
            continue;
        };
        let key = (content_checksum(&raw), raw.len());
        if let Some(&at) = known.get(&key) {
            contents[at].entries.push(entry);
            continue;
        }
        let payload = match hostable_payload(&raw) {
            Ok(payload) => payload,
            Err(error) => {
                warn!(
                    path = %entry_name(entry),
                    %error,
                    "Mod file not converted for a donor slot; it stays out"
                );
                outcome.refuse(entry, Refusal::NoFit);
                continue;
            }
        };
        known.insert(key, contents.len());
        contents.push(Content {
            entries: vec![entry],
            raw,
            payload,
        });
    }
    contents.sort_by_key(|content| (rank(&content.payload), Reverse(content.payload.len())));
    contents
}

pub fn host_overflow(
    pool: &mut CandidatePool,
    entries: &[&ModEntry],
    cancel: &AtomicBool,
) -> BorrowOutcome {
    let mut outcome = BorrowOutcome::default();
    let (banks, files): (Vec<_>, Vec<_>) = unique_contents(entries, cancel, &mut outcome)
        .into_iter()
        .partition(|content| is_bank(&content.entries[0].path, &content.raw));
    for bank in &banks {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let hosted = host_bank(pool, &bank.entries[0].path, &bank.raw)
            .map(|(donor, chunk)| {
                let target = BorrowTarget {
                    path_hash: donor.path_hash,
                    path: Some(donor.path.clone()),
                };
                (donor.placement(chunk), target)
            })
            .ok_or(Refusal::NoFit);
        outcome.record(bank, hosted);
    }
    let items: Vec<Item<'_>> = files
        .iter()
        .map(|content| Item {
            payload: &content.payload,
            ext: donor_extension(content),
            dummy_index: pool.next_dummy(),
        })
        .collect();
    let hosted = host_items(pool, &items, cancel);
    for ((content, item), hosted) in files.iter().zip(&items).zip(hosted) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let hosted = hosted.or_else(|refusal| {
            let smaller = host_smaller(pool, content, item.dummy_index, cancel).ok_or(refusal);
            outcome.lowered += usize::from(smaller.is_ok());
            smaller
        });
        outcome.record(content, hosted.map(borrowed));
    }
    stats::record(|s| {
        for refusal in outcome.refused.values() {
            match refusal {
                Refusal::NoFit => s.no_fitting_slot += 1,
                Refusal::PoolFull => s.pool_full += 1,
            }
        }
    });
    debug!(
        borrowed = outcome.placements.len(),
        skipped = outcome.skipped.len(),
        "Borrow pool hosted the entries that do not fit their own slot"
    );
    outcome
}

fn extension(path: &str) -> Option<&str> {
    path.rsplit_once('.').map(|(_, ext)| ext)
}

pub fn file_remap(redirects: &Redirects) -> BTreeMap<u64, u64> {
    redirects
        .iter()
        .map(|(hash, target)| (*hash, target.path_hash))
        .collect()
}

pub fn string_remap(
    redirects: &Redirects,
    original_paths: &HashMap<u64, String>,
) -> BTreeMap<Vec<u8>, Vec<u8>> {
    redirects
        .iter()
        .filter_map(|(hash, target)| {
            let old_path = original_paths.get(hash)?;
            let new_path = target.path.as_deref()?;
            Some((
                old_path.to_ascii_lowercase().into_bytes(),
                new_path.as_bytes().to_vec(),
            ))
        })
        .collect()
}

#[cfg(test)]
#[path = "place_tests/mod.rs"]
mod tests;
