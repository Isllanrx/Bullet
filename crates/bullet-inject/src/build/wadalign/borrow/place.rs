use super::super::plan::{ModEntry, Placement};
use super::pool::{BorrowSlot, CandidatePool, HostNeed};
use bullet_wad::align::{AlignError, align_zstd_chunk};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use tracing::{debug, warn};

const TEX_SIGNATURE: &[u8; 4] = b"TEX\0";

const MAX_SLOT_TRIES: usize = 16;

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
}

#[must_use]
pub fn links_borrowed_files(wad: &Path) -> bool {
    !wad.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().starts_with("ui."))
}

const SKN_MAGIC: [u8; 4] = [0x33, 0x22, 0x11, 0x00];
const SKL_MAGIC: [u8; 4] = [0x74, 0x27, 0x00, 0x00];

fn is_mesh_payload(payload: &[u8]) -> bool {
    matches!(payload.get(..4), Some(magic) if magic == SKN_MAGIC || magic == SKL_MAGIC)
}

fn align_into_slot(
    slot: &BorrowSlot,
    payload: &[u8],
    dummy_index: u32,
    want_ext: Option<&str>,
) -> Result<Vec<u8>, AlignError> {
    // Wwise bank 只有在 .bnk 槽里、按原路径加载时才有事件表；借到贴图槽后客户端读出来
    // 是「无事件」，整条音效静音，比不注入还差。类型不对就换下一个槽，全不对就保留官方 bank。
    if want_ext.is_some_and(|want| want.eq_ignore_ascii_case("bnk"))
        && !slot
            .path
            .as_deref()
            .and_then(|path| path.rsplit_once('.').map(|(_, ext)| ext))
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bnk"))
    {
        return Err(AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz: slot.spec.usz,
        });
    }
    // 网格按文件头的 parts/顶点/索引计数读取，payload 之后补的零不会被读到，
    // 所以「槽比 payload 大」是安全的（Bocchi 的 Battle Queen Katarina 就是这么放进字体槽的）。
    // 只有装不下时才必须换槽；截断尾部那条路始终不做，截断才是坏网格的原因。
    if is_mesh_payload(payload) && payload.len() > slot.spec.usz {
        return Err(AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz: slot.spec.usz,
        });
    }
    let padded = super::super::plan::pad_to_slot(payload, slot.spec.usz, dummy_index).ok_or(
        AlignError::UncompressedTooLarge {
            payload: payload.len(),
            usz: slot.spec.usz,
        },
    )?;
    align_zstd_chunk(&padded, slot.spec.csz, slot.spec.usz, slot.spec.checksum)
}

fn hostable_payload(entry: &ModEntry) -> Option<Vec<u8>> {
    let payload = entry.payload()?;
    if payload.starts_with(TEX_SIGNATURE) {
        return bullet_wad::tex_to_dds(&payload).ok();
    }
    Some(payload)
}

pub fn host_overflow(pool: &mut CandidatePool, entries: &[&ModEntry]) -> BorrowOutcome {
    let mut outcome = BorrowOutcome::default();
    for (index, entry) in entries.iter().enumerate() {
        let label = || {
            if entry.path.is_empty() {
                format!("{:016x}", entry.hash)
            } else {
                entry.path.clone()
            }
        };
        let wad = entry.game_wad.as_deref();
        if wad.is_none_or(|w| !links_borrowed_files(w)) {
            outcome.skipped.push(label());
            continue;
        }
        let Some(payload) = hostable_payload(entry) else {
            outcome.skipped.push(label());
            continue;
        };
        // prop（动画图 / 皮肤 bin）同样能借槽：pad_to_slot 会用 pad_prop_exact 补一个
        // dummy 对象，引用由 repoint_mod_bins 改写。以前在这里直接跳过，导致
        // 190 KB / 857 KB 的动画图在 14 MB 空槽还空着的情况下被报成 OUT，Ctrl+5 失效。
        let dummy_index = bullet_wad::prop::DUMMY_INDEX_BASE.wrapping_add(
            u32::try_from(index)
                .unwrap_or(0)
                .wrapping_mul(bullet_wad::prop::DUMMY_INDEX_STRIDE),
        );
        match host_payload(pool, extension(&entry.path), &payload, dummy_index) {
            Some((slot, chunk)) => {
                outcome.placements.push((
                    entry.hash,
                    Placement {
                        wad_path: slot.wad_path.clone(),
                        data_offset: slot.data_offset,
                        checksum: slot.spec.checksum,
                        chunk,
                    },
                ));
                outcome.redirects.insert(
                    entry.hash,
                    BorrowTarget {
                        path_hash: slot.path_hash,
                        path: slot.path.clone(),
                    },
                );
            }
            None => outcome.skipped.push(label()),
        }
    }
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

pub(super) fn host_payload(
    pool: &mut CandidatePool,
    ext: Option<&str>,
    payload: &[u8],
    dummy_index: u32,
) -> Option<(BorrowSlot, Vec<u8>)> {
    let need = HostNeed {
        wad: None,
        payload_len: payload.len(),
        prefer_ext: ext,
    };
    let mut rejected = Vec::new();
    let mut hosted = None;
    for _ in 0..MAX_SLOT_TRIES {
        // 网格按文件头计数读取，后面补的零不会被读；所以对网格优先挑最大的槽，
        // 压缩预算最宽，不会因为 8 次都撞在小槽的 csz 上限上而放弃。
        let taken = if is_mesh_payload(payload) {
            pool.take_host_big(&need)
        } else {
            pool.take_host(&need)
        };
        let Some(slot) = taken else {
            break;
        };
        match align_into_slot(&slot, payload, dummy_index, ext) {
            Ok(chunk) => {
                hosted = Some((slot, chunk));
                break;
            }
            Err(e) => {
                debug!(error = %e, "Borrowed slot does not take the payload; trying the next");
                rejected.push(slot);
            }
        }
    }
    for slot in rejected {
        pool.release(slot);
    }
    hosted
}

pub fn warn_unplaced(skipped: &[String]) {
    if let Some(first) = skipped.first() {
        warn!(
            entries = skipped.len(),
            first = %first,
            "Entries left out: no borrowed slot holds them, or they are a BIN or an interface file"
        );
    }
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
