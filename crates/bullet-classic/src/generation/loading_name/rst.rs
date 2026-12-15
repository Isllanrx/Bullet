use bullet_wad::hash::{content_checksum, wad_path_hash};

pub const RST_MASK: u64 = (1u64 << 38) - 1;
pub const TABLE_PATH: &str = "data/menu/en_us/lol.stringtable";
pub const RECORD_KEY_PREFIX: &str = "game_character_displayname_";
pub const RECORD_KEY_OWN_PREFIX: &str = "bllt_character_displayname_";

#[must_use]
pub fn table_hash() -> u64 {
    wad_path_hash(TABLE_PATH)
}

#[must_use]
pub fn key_hash(key: &str) -> u64 {
    let lower = key.to_ascii_lowercase();
    content_checksum(lower.as_bytes()) & RST_MASK
}

fn parse_header(table: &[u8]) -> Option<(usize, usize)> {
    if table.len() < 8 || &table[..3] != b"RST" || table[3] != 5 {
        return None;
    }
    let count = u32::from_le_bytes([table[4], table[5], table[6], table[7]]) as usize;
    let text_start = 8usize.checked_add(count.checked_mul(8)?)?;
    if text_start > table.len() {
        return None;
    }
    Some((count, text_start))
}

#[must_use]
pub fn read_text(table: &[u8], hash: u64) -> Option<String> {
    let (count, text_start) = parse_header(table)?;
    let idx = bullet_wad::simd::find_u64_masked(&table[8..text_start], count, RST_MASK, hash)?;
    let pos = 8 + idx * 8;
    let entry = u64::from_le_bytes([
        table[pos],
        table[pos + 1],
        table[pos + 2],
        table[pos + 3],
        table[pos + 4],
        table[pos + 5],
        table[pos + 6],
        table[pos + 7],
    ]);
    let offset = usize::try_from(entry >> 38).ok()?;
    let at = text_start.checked_add(offset)?;
    if at >= table.len() {
        return None;
    }
    let rel_end = bullet_wad::simd::find_zero(&table[at..])?;
    Some(String::from_utf8_lossy(&table[at..at + rel_end]).into_owned())
}

#[must_use]
pub fn with_texts(table: &[u8], updates: &[(String, String)]) -> Option<Vec<u8>> {
    let (count, text_start) = parse_header(table)?;
    let mut entries = Vec::with_capacity(count + updates.len());
    for i in 0..count {
        let pos = 8 + i * 8;
        entries.push(u64::from_le_bytes([
            table[pos],
            table[pos + 1],
            table[pos + 2],
            table[pos + 3],
            table[pos + 4],
            table[pos + 5],
            table[pos + 6],
            table[pos + 7],
        ]));
    }
    let mut appended = Vec::new();
    let base_text_len = table.len().checked_sub(text_start)?;
    let mut added_new_key = false;

    for (key, value) in updates {
        let kh = key_hash(key);
        let offset = base_text_len.checked_add(appended.len())?;
        let offset_u64 = u64::try_from(offset).ok()?;
        let new_entry = kh | (offset_u64 << 38);
        appended.extend_from_slice(value.as_bytes());
        appended.push(0);

        if let Some(slot) = entries.iter_mut().find(|e| (**e & RST_MASK) == kh) {
            *slot = new_entry;
        } else {
            entries.push(new_entry);
            added_new_key = true;
        }
    }

    if added_new_key {
        entries.sort_unstable_by_key(|e| *e & RST_MASK);
    }

    let total_entries = u32::try_from(entries.len()).ok()?;
    let mut out = Vec::with_capacity(8 + entries.len() * 8 + base_text_len + appended.len());
    out.extend_from_slice(&table[..4]);
    out.extend_from_slice(&total_entries.to_le_bytes());
    for e in entries {
        out.extend_from_slice(&e.to_le_bytes());
    }
    out.extend_from_slice(&table[text_start..]);
    out.extend_from_slice(&appended);
    Some(out)
}

#[must_use]
pub fn with_texts_compact(table: &[u8], updates: &[(String, String)]) -> Option<Vec<u8>> {
    use std::collections::HashMap;
    let (count, text_start) = parse_header(table)?;
    let mut rows: Vec<(u64, usize, Vec<u8>)> = Vec::with_capacity(count + updates.len());
    let mut by_hash: HashMap<u64, usize> = HashMap::with_capacity(count + updates.len());

    for i in 0..count {
        let pos = 8 + i * 8;
        let entry = u64::from_le_bytes([
            table[pos],
            table[pos + 1],
            table[pos + 2],
            table[pos + 3],
            table[pos + 4],
            table[pos + 5],
            table[pos + 6],
            table[pos + 7],
        ]);
        let hash = entry & RST_MASK;
        let offset = usize::try_from(entry >> 38).ok()?;
        let at = text_start.checked_add(offset)?;
        if at >= table.len() {
            return None;
        }
        let rel_end = bullet_wad::simd::find_zero(&table[at..])?;
        let idx = rows.len();
        rows.push((hash, offset, table[at..at + rel_end].to_vec()));
        by_hash.insert(hash, idx);
    }

    let mut added_new = false;
    let mut next_synth_offset = table.len();
    for (key, value) in updates {
        let hash = key_hash(key);
        if let Some(&idx) = by_hash.get(&hash) {
            rows[idx].2 = value.as_bytes().to_vec();
        } else {
            let idx = rows.len();
            rows.push((hash, next_synth_offset, value.as_bytes().to_vec()));
            next_synth_offset += 1;
            by_hash.insert(hash, idx);
            added_new = true;
        }
    }

    if added_new {
        rows.sort_unstable_by_key(|(h, _, _)| *h);
    }

    let mut unique: Vec<(usize, Vec<u8>)> = Vec::with_capacity(rows.len());
    let mut text_to_uid: HashMap<Vec<u8>, usize> = HashMap::with_capacity(rows.len());
    let mut row_uids: Vec<usize> = Vec::with_capacity(rows.len());
    for (_, orig_off, text) in &rows {
        let uid = match text_to_uid.get(text) {
            Some(&id) => {
                if *orig_off < unique[id].0 {
                    unique[id].0 = *orig_off;
                }
                id
            }
            None => {
                let id = unique.len();
                unique.push((*orig_off, text.clone()));
                text_to_uid.insert(text.clone(), id);
                id
            }
        };
        row_uids.push(uid);
    }

    let mut rev_order: Vec<usize> = (0..unique.len()).collect();
    rev_order.sort_unstable_by(|&a, &b| unique[a].1.iter().rev().cmp(unique[b].1.iter().rev()));

    let mut parent: Vec<usize> = (0..unique.len()).collect();
    for pair in rev_order.windows(2) {
        let shorter = pair[0];
        let longer = pair[1];
        if unique[longer].1.ends_with(&unique[shorter].1) {
            parent[shorter] = longer;
        }
    }
    let mut root_of = vec![0usize; unique.len()];
    for (i, slot) in root_of.iter_mut().enumerate() {
        let mut cur = i;
        while parent[cur] != cur {
            cur = parent[cur];
        }
        *slot = cur;
    }

    let mut roots: Vec<usize> = (0..unique.len()).filter(|&i| parent[i] == i).collect();
    roots.sort_unstable_by_key(|&uid| unique[uid].0);

    let mut text_buf: Vec<u8> = Vec::with_capacity(table.len().saturating_sub(text_start));
    let mut root_offset: Vec<u64> = vec![0u64; unique.len()];
    for uid in roots {
        root_offset[uid] = u64::try_from(text_buf.len()).ok()?;
        text_buf.extend_from_slice(&unique[uid].1);
        text_buf.push(0);
    }

    let mut entries: Vec<u64> = Vec::with_capacity(rows.len());
    for ((hash, _, _), uid) in rows.into_iter().zip(row_uids) {
        let root = root_of[uid];
        let delta = unique[root].1.len().checked_sub(unique[uid].1.len())?;
        let offset = root_offset[root].checked_add(u64::try_from(delta).ok()?)?;
        entries.push(hash | (offset << 38));
    }

    let total_entries = u32::try_from(entries.len()).ok()?;
    let mut out = Vec::with_capacity(8 + entries.len() * 8 + text_buf.len());
    out.extend_from_slice(&table[..4]);
    out.extend_from_slice(&total_entries.to_le_bytes());
    for e in entries {
        out.extend_from_slice(&e.to_le_bytes());
    }
    out.extend_from_slice(&text_buf);
    Some(out)
}

#[must_use]
pub fn patch_record_key(record: &[u8], alias: &str) -> Option<Vec<u8>> {
    let target = format!("{RECORD_KEY_PREFIX}{alias}");
    let target_bytes = target.as_bytes();
    let len_u16 = u16::try_from(target_bytes.len()).ok()?;
    let len_bytes = len_u16.to_le_bytes();
    let own_prefix = RECORD_KEY_OWN_PREFIX.as_bytes();
    let pattern_len = 2usize.checked_add(target_bytes.len())?;
    if record.len() < pattern_len {
        return None;
    }

    let mut out = record.to_vec();
    let mut found = false;
    let mut i = 0usize;
    let limit = record.len() - pattern_len;
    while i <= limit {
        let Some(rel) =
            bullet_wad::simd::find_byte_pair(&out[i..=limit + 1], len_bytes[0], len_bytes[1])
        else {
            break;
        };
        let pos = i + rel;
        if out[pos + 2..pos + pattern_len].eq_ignore_ascii_case(target_bytes) {
            out[pos + 2..pos + 2 + own_prefix.len()].copy_from_slice(own_prefix);
            found = true;
            i = pos + pattern_len;
        } else {
            i = pos + 1;
        }
    }
    found.then_some(out)
}
