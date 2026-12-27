use std::collections::{BTreeMap, BTreeSet};

use super::units::{UnitSnapshot, tag_prefix_end};
use crate::sound_bank::wwise_id;

pub(super) struct Candidate {
    pub priority: isize,
    pub is_base: bool,
    pub unit: usize,
    pub name: String,
    pub prefix_end: usize,
    pub suffix_start: usize,
    pub listed: bool,
}

pub(super) fn build_priorities(tags: &[String], base_tags: &[String]) -> Vec<(String, isize)> {
    let mut priorities: Vec<(String, isize)> = tags
        .iter()
        .filter(|t| !t.is_empty())
        .enumerate()
        .map(|(i, t)| (t.clone(), i as isize))
        .collect();
    let unconsulted: Vec<String> = base_tags
        .iter()
        .filter(|b| !b.is_empty() && !tags.iter().any(|t| t.eq_ignore_ascii_case(b)))
        .cloned()
        .collect();
    for (i, tag) in unconsulted.iter().enumerate() {
        priorities.push((tag.clone(), i as isize - unconsulted.len() as isize));
    }
    priorities
}

pub(super) fn collect_candidates(
    units: &[UnitSnapshot],
    priorities: &[(String, isize)],
    is_base: &dyn Fn(&str) -> bool,
) -> BTreeMap<(String, String), Vec<Candidate>> {
    let mut candidates: BTreeMap<(String, String), Vec<Candidate>> = BTreeMap::new();
    for (unit_idx, u) in units.iter().enumerate() {
        for name in &u.events {
            let Some(pe) = tag_prefix_end(name) else {
                continue;
            };
            let rest = &name[pe..];
            for (tag, priority) in priorities {
                if rest.len() <= tag.len()
                    || !rest[..tag.len()].eq_ignore_ascii_case(tag)
                    || !rest[tag.len()..].starts_with('_')
                {
                    continue;
                }
                let ss = pe + tag.len() + 1;
                let key = (
                    name[..pe].to_ascii_lowercase(),
                    name[ss..].to_ascii_lowercase(),
                );
                candidates.entry(key).or_default().push(Candidate {
                    priority: *priority,
                    is_base: is_base(tag),
                    unit: unit_idx,
                    name: name.clone(),
                    prefix_end: pe,
                    suffix_start: ss,
                    listed: true,
                });
            }
        }
    }
    candidates
}

pub(super) fn plan_aliases(
    winner: &Candidate,
    prefix: &str,
    suffix: &str,
    default_names: Vec<String>,
    removed_tags: &[String],
    bank_events: &BTreeMap<u32, Vec<usize>>,
    posted: &BTreeSet<u32>,
) -> Vec<String> {
    let mut aliases = if winner.is_base {
        Vec::new()
    } else {
        default_names
    };
    for dtag in removed_tags {
        let alias = format!("{prefix}{dtag}_{suffix}");
        let aid = wwise_id(&alias);
        if alias.eq_ignore_ascii_case(&winner.name)
            || aliases.iter().any(|a| a.eq_ignore_ascii_case(&alias))
            || bank_events.contains_key(&aid)
        {
            continue;
        }
        if winner.is_base && !posted.contains(&aid) {
            continue;
        }
        aliases.push(alias);
    }
    aliases
}
