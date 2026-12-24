use std::collections::BTreeSet;

use bullet_wad::prop::tree;
use bullet_wad::prop::{parse_prop_file, serialize_prop_file};

use super::clip_family::{conditional, while_buff};
use super::scripts;
use crate::clip_alias::clip_entries;
use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, clip_at, h, hash_list, hash_value, named, pointer};

const RUN_HOMEGUARD: u32 = 0x9056_3b89;
const RUN_FAST: u32 = 0xa6f6_7bd9;
const RUN_HASTE: u32 = 0x26aa_b29a;
const RUN_ULT: u32 = 0x1ed1_de36;

enum When {
    Buff(&'static str),
    Homeguard,
}

enum Plays {
    Usual,
    Clip(u32),
    UsualAfter(u32),
}

struct Change {
    clip: u32,
    during: Plays,
    otherwise: Plays,
}

pub struct ClipLook {
    alias: &'static str,
    skin: u32,
    when: When,
    changes: &'static [Change],
}

const DARIUS_AXE: [Change; 2] = [
    Change {
        clip: 0xd991_9b4c,
        during: Plays::Usual,
        otherwise: Plays::UsualAfter(0x8f45_a031),
    },
    Change {
        clip: 0x160b_54db,
        during: Plays::Usual,
        otherwise: Plays::UsualAfter(0x2b4d_079c),
    },
];

const fn homeguard(clip: u32) -> Change {
    Change {
        clip,
        during: Plays::Clip(RUN_HOMEGUARD),
        otherwise: Plays::Usual,
    }
}

const LOOKS: [ClipLook; 5] = [
    ClipLook {
        alias: "Darius",
        skin: 15,
        when: When::Buff("DariusNoxianTacticsONH"),
        changes: &DARIUS_AXE,
    },
    ClipLook {
        alias: "Darius",
        skin: 64,
        when: When::Buff("DariusNoxianTacticsONH"),
        changes: &DARIUS_AXE,
    },
    ClipLook {
        alias: "Lucian",
        skin: 8,
        when: When::Homeguard,
        changes: &[homeguard(RUN_FAST), homeguard(RUN_HASTE)],
    },
    ClipLook {
        alias: "MasterYi",
        skin: 11,
        when: When::Homeguard,
        changes: &[homeguard(RUN_HASTE)],
    },
    ClipLook {
        alias: "MasterYi",
        skin: 11,
        when: When::Buff("Highlander"),
        changes: &[Change {
            clip: RUN_HASTE,
            during: Plays::Clip(RUN_ULT),
            otherwise: Plays::Usual,
        }],
    },
];

#[must_use]
pub fn clip_looks_of(alias: &str, family: &[u32]) -> Vec<&'static ClipLook> {
    LOOKS
        .iter()
        .filter(|look| look.alias.eq_ignore_ascii_case(alias) && family.contains(&look.skin))
        .collect()
}

pub fn clip_looks(
    graph_bin: &[u8],
    graph_key: u32,
    record: &[u8],
    looks: &[&ClipLook],
) -> Result<Result<Vec<u8>, &'static str>, ClassicError> {
    let known = scripts(record)?;
    let mut file = parse_prop_file(graph_bin).map_err(bin_error)?;
    let Some(at) = file.entries.iter().position(|e| e.key_hash == graph_key) else {
        return Ok(Err("no_graph"));
    };
    let mut graph = tree::parse_fields(&file.entries[at].body).map_err(bin_error)?;
    let Some(entries) = clip_entries(&mut graph) else {
        return Ok(Err("no_clips"));
    };
    let present: BTreeSet<u32> = entries.iter().filter_map(|(k, _)| k.as_u32()).collect();
    for (step, look) in looks.iter().enumerate() {
        if let When::Buff(buff) = look.when
            && !known.iter().any(|s| s.name.eq_ignore_ascii_case(buff))
        {
            return Ok(Err("clip_look_state_missing"));
        }
        for change in look.changes {
            let needed = [&change.during, &change.otherwise]
                .into_iter()
                .filter_map(|plays| match plays {
                    Plays::Usual => None,
                    Plays::Clip(clip) | Plays::UsualAfter(clip) => Some(*clip),
                });
            if !needed.chain([change.clip]).all(|c| present.contains(&c)) {
                return Ok(Err("clip_look_clip_missing"));
            }
            let Some(at) = clip_at(entries, change.clip) else {
                return Ok(Err("clip_look_clip_missing"));
            };
            let kept = h(&format!("Bullet/Look{step}_{:08x}", change.clip));
            let mut target = |plays: &Plays| match plays {
                Plays::Usual => kept,
                Plays::Clip(clip) => *clip,
                Plays::UsualAfter(first) => {
                    let both = h(&format!("Bullet/After{step}_{:08x}", change.clip));
                    let order = pointer(
                        "SequencerClipData",
                        vec![named("mClipNameList", hash_list(&[*first, kept]))],
                    );
                    entries.push((hash_value(both), order));
                    both
                }
            };
            let (during, otherwise) = (target(&change.during), target(&change.otherwise));
            let updater = match look.when {
                When::Buff(buff) => while_buff(buff),
                When::Homeguard => pointer("IsHomeguardParametricUpdater", Vec::new()),
            };
            let original =
                std::mem::replace(&mut entries[at].1, conditional(updater, during, otherwise));
            entries.push((hash_value(kept), original));
        }
    }
    file.entries[at].body = tree::write_fields(&graph).map_err(bin_error)?;
    Ok(Ok(serialize_prop_file(&file).map_err(bin_error)?))
}

#[cfg(test)]
mod tests;
