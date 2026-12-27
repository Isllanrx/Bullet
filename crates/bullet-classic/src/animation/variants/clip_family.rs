use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::tree::{self, Value};
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::{SpellState, has_buff};
use crate::clip_alias::{clip_entries, clip_keys, spell_slot_clip};
use crate::error::ClassicError;
use crate::gear_toggle::{
    ClipEntries, bin_error, clip_at, clip_refs, h, hash_value, named, pointer, rename_refs,
};

const PRIME: u32 = 0x0100_0193;
const PRIME_INVERSE: u32 = 0x359c_449b;
const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
const MAX_SUFFIX: usize = 4;
const MIN_COVERED: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipFamily {
    pub graph: Vec<u8>,
    pub suffix: String,
    pub state: SpellState,
    pub clips: Vec<(u32, u32)>,
}

pub(super) fn extend(hash: u32, text: &[u8]) -> u32 {
    text.iter().fold(hash, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(PRIME)
    })
}

pub(super) fn shorten(hash: u32, text: &[u8]) -> u32 {
    text.iter().rev().fold(hash, |hash, byte| {
        hash.wrapping_mul(PRIME_INVERSE) ^ u32::from(*byte)
    })
}

struct Search<'a> {
    unused: &'a BTreeSet<u32>,
    low_bits: Vec<bool>,
    found: BTreeSet<Vec<u8>>,
}

impl Search<'_> {
    fn holds(&self, hash: u32) -> bool {
        self.low_bits[(hash & 0xffff) as usize] && self.unused.contains(&hash)
    }

    fn test(&mut self, hashes: &[u32], suffix: &[u8]) {
        if hashes.iter().filter(|hash| self.holds(**hash)).count() >= MIN_COVERED {
            self.found.insert(suffix.to_vec());
        }
    }

    fn walk(&mut self, hashes: &[u32], suffix: &mut Vec<u8>) {
        for byte in ALPHABET {
            let mut next = [0u32; 4];
            for (slot, hash) in next.iter_mut().zip(hashes) {
                *slot = extend(*hash, &[*byte]);
            }
            let next = &next[..hashes.len()];
            suffix.push(*byte);
            self.test(next, suffix);
            if suffix.len() < MAX_SUFFIX {
                self.walk(next, suffix);
            }
            suffix.pop();
        }
    }
}

fn suffixes(unused: &BTreeSet<u32>, spells: &[u32], states: &[SpellState]) -> BTreeSet<Vec<u8>> {
    let mut low_bits = vec![false; 0x1_0000];
    for hash in unused {
        low_bits[(hash & 0xffff) as usize] = true;
    }
    let mut search = Search {
        unused,
        low_bits,
        found: BTreeSet::new(),
    };
    search.walk(spells, &mut Vec::with_capacity(MAX_SUFFIX));
    for state in states {
        let script = state.script.to_ascii_lowercase();
        for suffix in [script.clone(), format!("_{script}")] {
            let hashes: Vec<u32> = spells
                .iter()
                .map(|hash| extend(*hash, suffix.as_bytes()))
                .collect();
            search.test(&hashes, suffix.as_bytes());
        }
    }
    search.found
}

pub(super) fn while_true(driver: Value) -> Value {
    pointer(
        "LogicDriverBoolParametricUpdater",
        vec![named("driver", driver)],
    )
}

pub(super) fn while_buff(buff: &str) -> Value {
    while_true(has_buff(buff))
}

pub(super) fn conditional(updater: Value, during: u32, otherwise: u32) -> Value {
    pointer(
        "ConditionBoolClipData",
        vec![
            named("Updater", updater),
            named("mTrueConditionClipName", hash_value(during)),
            named("mFalseConditionClipName", hash_value(otherwise)),
        ],
    )
}

pub(super) fn cut_loops(entries: &mut ClipEntries, branches: [u32; 2], clip: u32, kept: u32) {
    let mut queue = branches.to_vec();
    let mut seen = BTreeSet::new();
    let mut refs = Vec::new();
    while let Some(next) = queue.pop() {
        if !seen.insert(next) {
            continue;
        }
        let Some(at) = clip_at(entries, next) else {
            continue;
        };
        refs.clear();
        clip_refs(&entries[at].1, &mut refs);
        if refs.contains(&clip) {
            let renames = BTreeMap::from([(clip, kept)]);
            for (_, other) in entries.iter_mut() {
                rename_refs(other, &renames);
            }
            return;
        }
        queue.extend_from_slice(&refs);
    }
}

fn uncovered(
    suffix: &[u8],
    spells: &[(usize, u32)],
    unused: &BTreeSet<u32>,
    states: &[SpellState],
) -> Option<SpellState> {
    let left: Vec<usize> = spells
        .iter()
        .filter(|(_, clip)| !unused.contains(&extend(*clip, suffix)))
        .map(|(slot, _)| *slot)
        .collect();
    match left.as_slice() {
        [slot] => states
            .iter()
            .find(|state| state.slot == *slot && state.has_buff)
            .cloned(),
        _ => None,
    }
}

pub fn clip_family(
    graph_bin: &[u8],
    graph_key: u32,
    base_graph_bin: &[u8],
    base_graph_key: u32,
    states: &[SpellState],
) -> Result<Result<ClipFamily, &'static str>, ClassicError> {
    let Some(base) = clip_keys(base_graph_bin, base_graph_key)? else {
        return Ok(Err("no_default_graph"));
    };
    let mut file = parse_prop_file(graph_bin).map_err(bin_error)?;
    let Some(at) = file.entries.iter().position(|e| e.key_hash == graph_key) else {
        return Ok(Err("no_graph"));
    };
    let mut graph = tree::parse_fields(&file.entries[at].body).map_err(bin_error)?;
    let mut used = Vec::new();
    for field in &graph {
        clip_refs(&field.value, &mut used);
    }
    let Some(entries) = clip_entries(&mut graph) else {
        return Ok(Err("no_clips"));
    };
    let present: BTreeSet<u32> = entries.iter().filter_map(|(k, _)| k.as_u32()).collect();
    let unused: BTreeSet<u32> = present
        .iter()
        .copied()
        .filter(|key| !base.contains(key) && !used.contains(key))
        .collect();
    let spells: Vec<(usize, u32)> = (0..4)
        .map(|slot| (slot, spell_slot_clip(slot)))
        .filter(|(_, clip)| present.contains(clip))
        .collect();
    if unused.len() < MIN_COVERED || spells.len() <= MIN_COVERED {
        return Ok(Err("no_unused_variants"));
    }
    let hashes: Vec<u32> = spells.iter().map(|(_, clip)| *clip).collect();
    let found = suffixes(&unused, &hashes, states);
    if found.is_empty() {
        return Ok(Err("no_spell_variants"));
    }
    let families: Vec<(&Vec<u8>, SpellState)> = found
        .iter()
        .filter_map(|suffix| Some((suffix, uncovered(suffix, &spells, &unused, states)?)))
        .collect();
    let [(suffix, state)] = families.as_slice() else {
        return Ok(Err("variant_state_unknown"));
    };
    let mut pairs = BTreeMap::new();
    for variant in &unused {
        let stem = shorten(*variant, suffix);
        if let Some(clip) = [stem, extend(stem, b"1")]
            .into_iter()
            .find(|clip| present.contains(clip))
        {
            pairs.insert(clip, *variant);
        }
    }
    if pairs.keys().all(|clip| hashes.contains(clip)) {
        return Ok(Err("variants_only_of_spells"));
    }
    let mut clips = Vec::new();
    for (clip, variant) in pairs {
        let Some(at) = clip_at(entries, clip) else {
            continue;
        };
        let kept = h(&format!("Bullet/Resting_{clip:08x}"));
        cut_loops(entries, [variant, kept], clip, kept);
        let original = std::mem::replace(
            &mut entries[at].1,
            conditional(while_buff(&state.script), variant, kept),
        );
        entries.push((hash_value(kept), original));
        clips.push((clip, variant));
    }
    file.entries[at].body = tree::write_fields(&graph).map_err(bin_error)?;
    Ok(Ok(ClipFamily {
        graph: serialize_prop_file(&file).map_err(bin_error)?,
        suffix: String::from_utf8_lossy(suffix).into_owned(),
        state: state.clone(),
        clips,
    }))
}
