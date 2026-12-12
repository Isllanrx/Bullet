use super::*;

fn reference_offsets_in_value(
    cursor: &mut Cursor<'_>,
    kind: u8,
    depth: usize,
    out: &mut Vec<usize>,
) -> Result<(), WadError> {
    if depth > MAX_FIELD_DEPTH {
        return Err(WadError::InvalidProp(format!(
            "fields nested deeper than {MAX_FIELD_DEPTH}"
        )));
    }
    match kind {
        FIELD_HASH if cursor.value_size(kind) == Some(8) => {
            cursor.take(8, "wide hash")?;
        }
        FIELD_HASH | FIELD_LINK => {
            let at = cursor.at;
            cursor.take(4, "reference")?;
            out.push(at);
        }
        FIELD_LIST | FIELD_LIST2 => {
            let element = cursor.take(1, "list element type")?[0];
            cursor.u32("list size")?;
            let count = cursor.count("list count", &[element])?;
            for _ in 0..count {
                reference_offsets_in_value(cursor, element, depth + 1, out)?;
            }
        }
        FIELD_POINTER | FIELD_EMBED => {
            if cursor.u32("class")? != 0 {
                cursor.u32("struct size")?;
                reference_offsets_in_fields(cursor, depth + 1, out)?;
            }
        }
        FIELD_OPTION => {
            let inner = cursor.take(1, "option type")?[0];
            if cursor.take(1, "option count")?[0] != 0 {
                reference_offsets_in_value(cursor, inner, depth + 1, out)?;
            }
        }
        FIELD_MAP => {
            let key_kind = cursor.take(1, "map key type")?[0];
            let value_kind = cursor.take(1, "map value type")?[0];
            cursor.u32("map size")?;
            let count = cursor.count("map count", &[key_kind, value_kind])?;
            for _ in 0..count {
                if key_kind == FIELD_LINK {
                    out.push(cursor.at);
                }
                skip_field_value(cursor, key_kind)?;
                reference_offsets_in_value(cursor, value_kind, depth + 1, out)?;
            }
        }
        _ => skip_field_value(cursor, kind)?,
    }
    Ok(())
}

fn reference_offsets_in_fields(
    cursor: &mut Cursor<'_>,
    depth: usize,
    out: &mut Vec<usize>,
) -> Result<(), WadError> {
    let count = cursor.u16("field count")?;
    for _ in 0..count {
        cursor.u32("field name")?;
        let kind = cursor.take(1, "field type")?[0];
        reference_offsets_in_value(cursor, kind, depth, out)?;
    }
    Ok(())
}

fn reference_offsets(body: &[u8]) -> Result<Vec<usize>, WadError> {
    let mut out = Vec::new();
    let wide = tree::hash_widths(body)?;
    reference_offsets_in_fields(&mut Cursor::new(body, &wide), 0, &mut out)?;
    Ok(out)
}

fn u32_at(body: &[u8], at: usize) -> Result<u32, WadError> {
    body.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| WadError::InvalidProp(format!("truncated reference at offset {at}")))
}

pub fn reference_values(body: &[u8]) -> Result<Vec<u32>, WadError> {
    reference_offsets(body)?
        .into_iter()
        .map(|at| u32_at(body, at))
        .collect()
}

pub fn remap_references(
    body: &mut [u8],
    map: &std::collections::BTreeMap<u32, u32>,
) -> Result<usize, WadError> {
    let offsets = reference_offsets(body)?;
    let mut changed = 0;
    for at in offsets {
        let Some(&target) = map.get(&u32_at(body, at)?) else {
            continue;
        };
        let slot = body
            .get_mut(at..at + 4)
            .ok_or_else(|| WadError::InvalidProp(format!("truncated reference at offset {at}")))?;
        slot.copy_from_slice(&target.to_le_bytes());
        changed += 1;
    }
    Ok(changed)
}

const FIELD_FILE: u8 = 18;

fn repoint_offsets_in_value(
    cursor: &mut Cursor<'_>,
    kind: u8,
    depth: usize,
    files: &mut Vec<usize>,
    strings: &mut Vec<(usize, usize)>,
) -> Result<(), WadError> {
    if depth > MAX_FIELD_DEPTH {
        return Err(WadError::InvalidProp(format!(
            "fields nested deeper than {MAX_FIELD_DEPTH}"
        )));
    }
    match kind {
        FIELD_FILE => {
            let at = cursor.at;
            cursor.take(8, "file reference")?;
            files.push(at);
        }
        FIELD_STRING => {
            let at = cursor.at;
            let len = cursor.u16("string length")? as usize;
            cursor.take(len, "string")?;
            strings.push((at, len));
        }
        FIELD_LIST | FIELD_LIST2 => {
            let element = cursor.take(1, "list element type")?[0];
            cursor.u32("list size")?;
            let count = cursor.count("list count", &[element])?;
            for _ in 0..count {
                repoint_offsets_in_value(cursor, element, depth + 1, files, strings)?;
            }
        }
        FIELD_POINTER | FIELD_EMBED => {
            if cursor.u32("class")? != 0 {
                cursor.u32("struct size")?;
                repoint_offsets_in_fields(cursor, depth + 1, files, strings)?;
            }
        }
        FIELD_OPTION => {
            let inner = cursor.take(1, "option type")?[0];
            if cursor.take(1, "option count")?[0] != 0 {
                repoint_offsets_in_value(cursor, inner, depth + 1, files, strings)?;
            }
        }
        FIELD_MAP => {
            let key_kind = cursor.take(1, "map key type")?[0];
            let value_kind = cursor.take(1, "map value type")?[0];
            cursor.u32("map size")?;
            let count = cursor.count("map count", &[key_kind, value_kind])?;
            for _ in 0..count {
                repoint_offsets_in_value(cursor, key_kind, depth + 1, files, strings)?;
                repoint_offsets_in_value(cursor, value_kind, depth + 1, files, strings)?;
            }
        }
        _ => skip_field_value(cursor, kind)?,
    }
    Ok(())
}

fn repoint_offsets_in_fields(
    cursor: &mut Cursor<'_>,
    depth: usize,
    files: &mut Vec<usize>,
    strings: &mut Vec<(usize, usize)>,
) -> Result<(), WadError> {
    let count = cursor.u16("field count")?;
    for _ in 0..count {
        cursor.u32("field name")?;
        let kind = cursor.take(1, "field type")?[0];
        repoint_offsets_in_value(cursor, kind, depth, files, strings)?;
    }
    Ok(())
}

pub fn repoint_file_refs(
    body: &[u8],
    files: &std::collections::BTreeMap<u64, u64>,
    strings: &std::collections::BTreeMap<Vec<u8>, Vec<u8>>,
) -> Result<Option<Vec<u8>>, WadError> {
    let wide = tree::hash_widths(body)?;
    let mut file_offsets = Vec::new();
    let mut string_spans = Vec::new();
    repoint_offsets_in_fields(
        &mut Cursor::new(body, &wide),
        0,
        &mut file_offsets,
        &mut string_spans,
    )?;

    let mut out = body.to_vec();
    for at in file_offsets {
        let current = u64::from_le_bytes(
            body.get(at..at + 8)
                .ok_or_else(|| WadError::InvalidProp(format!("truncated file ref at {at}")))?
                .try_into()
                .map_err(|_| WadError::InvalidProp(format!("file ref width at {at}")))?,
        );
        if let Some(&target) = files.get(&current) {
            out[at..at + 8].copy_from_slice(&target.to_le_bytes());
        }
    }
    for (at, len) in string_spans {
        let text = body
            .get(at + 2..at + 2 + len)
            .ok_or_else(|| WadError::InvalidProp(format!("truncated string at {at}")))?;
        if let Some(replacement) = strings.get(text) {
            if replacement.len() != len {
                return Ok(None);
            }
            out[at + 2..at + 2 + len].copy_from_slice(replacement);
        }
    }
    Ok(Some(out))
}

pub fn entry_references(body: &[u8]) -> Result<(Vec<u64>, Vec<Vec<u8>>), WadError> {
    let wide = tree::hash_widths(body)?;
    let mut file_offsets = Vec::new();
    let mut string_spans = Vec::new();
    repoint_offsets_in_fields(
        &mut Cursor::new(body, &wide),
        0,
        &mut file_offsets,
        &mut string_spans,
    )?;

    let mut files = Vec::with_capacity(file_offsets.len());
    for at in file_offsets {
        let bytes = body
            .get(at..at + 8)
            .ok_or_else(|| WadError::InvalidProp(format!("truncated file ref at {at}")))?;
        files.push(u64::from_le_bytes(bytes.try_into().map_err(|_| {
            WadError::InvalidProp(format!("file ref width at {at}"))
        })?));
    }

    let mut strings = Vec::with_capacity(string_spans.len());
    for (at, len) in string_spans {
        let text = body
            .get(at + 2..at + 2 + len)
            .ok_or_else(|| WadError::InvalidProp(format!("truncated string at {at}")))?;
        strings.push(text.to_vec());
    }
    Ok((files, strings))
}

#[cfg(test)]
mod repoint_tests {
    use super::*;
    use std::collections::BTreeMap;

    fn field_blob() -> (Vec<u8>, usize) {
        let mut body = Vec::new();
        body.extend_from_slice(&2u16.to_le_bytes());
        body.extend_from_slice(&0xAAAA_AAAAu32.to_le_bytes());
        body.push(FIELD_FILE);
        let file_at = body.len();
        body.extend_from_slice(&0x1111_1111_1111_1111u64.to_le_bytes());
        body.extend_from_slice(&0xBBBB_BBBBu32.to_le_bytes());
        body.push(FIELD_STRING);
        body.extend_from_slice(&(b"OldName".len() as u16).to_le_bytes());
        body.extend_from_slice(b"OldName");
        (body, file_at)
    }

    #[test]
    fn repoints_file_hash_and_same_length_string_in_place() {
        let (body, file_at) = field_blob();
        let mut files = BTreeMap::new();
        files.insert(0x1111_1111_1111_1111u64, 0x2222_2222_2222_2222u64);
        let mut strings = BTreeMap::new();
        strings.insert(b"OldName".to_vec(), b"NewName".to_vec());

        let out = repoint_file_refs(&body, &files, &strings)
            .expect("walk ok")
            .expect("in place");
        assert_eq!(
            &out[file_at..file_at + 8],
            &0x2222_2222_2222_2222u64.to_le_bytes()
        );
        assert!(out.windows(7).any(|w| w == b"NewName"));
    }

    #[test]
    fn different_length_string_forces_reencode() {
        let (body, _) = field_blob();
        let mut strings = BTreeMap::new();
        strings.insert(b"OldName".to_vec(), b"MuchLongerName".to_vec());
        let result = repoint_file_refs(&body, &BTreeMap::new(), &strings).expect("walk ok");
        assert!(result.is_none());
    }
}
