use std::collections::{HashMap, HashSet};

use super::super::{FIELD_HASH, PROP_SIGNATURE, parse_prop_file, serialize_prop_file};
use super::*;
use crate::hash::prop_key_hash;

pub const FIELD_FILE: u8 = 18;
const WIDE_HASH: usize = 8;

type Owner = (u32, u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    kind: u8,
    inner: Option<u8>,
    wide: bool,
}

impl Shape {
    fn of(value: &Value) -> Self {
        let (kind, inner) = match value {
            Value::Raw { kind, .. } | Value::Struct { kind, .. } => (*kind, None),
            Value::List { kind, element, .. } => (*kind, Some(*element)),
            Value::Optional { inner, .. } => (FIELD_OPTION, Some(*inner)),
            Value::Map { value, .. } => (FIELD_MAP, Some(*value)),
        };
        let wide =
            matches!(value, Value::Raw { kind: FIELD_HASH, bytes } if bytes.len() == WIDE_HASH);
        Self { kind, inner, wide }
    }
}

fn each_value(owner: Option<Owner>, value: &Value, visit: &mut dyn FnMut(Option<Owner>, &Value)) {
    visit(owner, value);
    match value {
        Value::Struct { class, fields, .. } => each_field(*class, fields, visit),
        Value::List { items, .. } => items.iter().for_each(|item| each_value(None, item, visit)),
        Value::Optional {
            value: Some(inner), ..
        } => each_value(None, inner, visit),
        Value::Map { entries, .. } => entries.iter().for_each(|(k, v)| {
            each_value(None, k, visit);
            each_value(None, v, visit);
        }),
        Value::Raw { .. } | Value::Optional { value: None, .. } => {}
    }
}

fn each_field(class: u32, fields: &[Field], visit: &mut dyn FnMut(Option<Owner>, &Value)) {
    for field in fields {
        each_value(Some((class, field.name)), &field.value, visit);
    }
}

#[derive(Debug, Default)]
pub struct Texts {
    by_key: HashMap<u32, String>,
    by_file: HashMap<u64, String>,
}

impl Texts {
    pub fn add(&mut self, text: &str) {
        self.by_key
            .entry(prop_key_hash(text))
            .or_insert_with(|| text.to_owned());
        self.by_file
            .entry(file_hash(text.as_bytes()))
            .or_insert_with(|| text.to_owned());
    }

    pub fn add_all(&mut self, class: u32, fields: &[Field]) {
        each_field(class, fields, &mut |_, value| {
            if let Value::Raw {
                kind: FIELD_STRING,
                bytes,
            } = value
                && let Ok(text) = std::str::from_utf8(bytes.get(2..).unwrap_or_default())
            {
                self.add(text);
            }
        });
    }
}

#[derive(Debug, Default)]
pub struct FieldShapes(HashMap<Owner, Shape>);

impl FieldShapes {
    pub fn record(&mut self, class: u32, fields: &[Field]) {
        each_field(class, fields, &mut |owner, value| {
            if let Some(owner) = owner {
                self.0.entry(owner).or_insert_with(|| Shape::of(value));
            }
        });
    }

    #[must_use]
    pub fn knows(&self, owner: &(u32, u32)) -> bool {
        self.0.contains_key(owner)
    }

    #[must_use]
    pub fn needs_texts(&self, class: u32, fields: &[Field]) -> bool {
        let mut needed = false;
        each_field(class, fields, &mut |owner, value| {
            let expected = owner.and_then(|owner| self.0.get(&owner));
            needed |= matches!(
                (value, expected.map(|shape| shape.kind)),
                (
                    Value::Raw {
                        kind: FIELD_HASH,
                        ..
                    },
                    Some(FIELD_FILE)
                ) | (
                    Value::Raw {
                        kind: FIELD_FILE,
                        ..
                    },
                    Some(FIELD_STRING)
                )
            );
        });
        needed
    }

    pub fn to_current_types(&self, class: u32, fields: &mut [Field], texts: &Texts) -> usize {
        fields
            .iter_mut()
            .map(|field| {
                let expected = self.0.get(&(class, field.name)).copied();
                expected.map_or(0, |shape| retype(&mut field.value, shape, texts))
                    + self.nested_to_current_types(&mut field.value, texts)
            })
            .sum()
    }

    fn nested_to_current_types(&self, value: &mut Value, texts: &Texts) -> usize {
        match value {
            Value::Struct { class, fields, .. } => self.to_current_types(*class, fields, texts),
            Value::List { items, .. } => items
                .iter_mut()
                .map(|item| self.nested_to_current_types(item, texts))
                .sum(),
            Value::Optional {
                value: Some(inner), ..
            } => self.nested_to_current_types(inner, texts),
            Value::Map { entries, .. } => entries
                .iter_mut()
                .map(|(k, v)| {
                    self.nested_to_current_types(k, texts) + self.nested_to_current_types(v, texts)
                })
                .sum(),
            Value::Raw { .. } | Value::Optional { value: None, .. } => 0,
        }
    }
}

fn text_fields(class: u32, fields: &[Field], found: &mut HashSet<Owner>) {
    each_field(class, fields, &mut |owner, value| {
        if let (Some(owner), Value::Raw { kind, .. }) = (owner, value)
            && matches!(*kind, FIELD_STRING | FIELD_HASH | FIELD_FILE)
        {
            found.insert(owner);
        }
    });
}

fn retype_raw(kind: u8, bytes: &[u8], expected: Shape, texts: &Texts) -> Option<Value> {
    match (kind, expected.kind) {
        (FIELD_STRING, FIELD_FILE) => Some(file_from_string(bytes)),
        (FIELD_STRING, FIELD_HASH) => Some(hash_from_string(bytes, expected.wide)),
        (FIELD_HASH, FIELD_FILE) => {
            let key = u32::from_le_bytes(bytes.try_into().ok()?);
            Some(file_value(texts.by_key.get(&key)?.as_bytes()))
        }
        (FIELD_FILE, FIELD_STRING) => {
            let file = u64::from_le_bytes(bytes.try_into().ok()?);
            let text = texts.by_file.get(&file)?;
            let mut bytes = u16::try_from(text.len()).ok()?.to_le_bytes().to_vec();
            bytes.extend_from_slice(text.as_bytes());
            Some(Value::Raw {
                kind: FIELD_STRING,
                bytes,
            })
        }
        _ => None,
    }
}

fn retype(value: &mut Value, expected: Shape, texts: &Texts) -> usize {
    let wants_file = |kind: u8| kind == FIELD_STRING && expected.inner == Some(FIELD_FILE);
    match value {
        Value::Raw { kind, bytes } => match retype_raw(*kind, bytes, expected, texts) {
            Some(current) => {
                *value = current;
                1
            }
            None => 0,
        },
        Value::Optional { inner, value } if expected.kind == FIELD_OPTION && wants_file(*inner) => {
            *inner = FIELD_FILE;
            if let Some(present) = value {
                if let Value::Raw { bytes, .. } = present.as_ref() {
                    **present = file_from_string(bytes);
                }
            }
            1
        }
        Value::List {
            kind,
            element,
            items,
        } if *kind == expected.kind && wants_file(*element) => {
            *element = FIELD_FILE;
            for item in items.iter_mut() {
                if let Value::Raw { bytes, .. } = item {
                    *item = file_from_string(bytes);
                }
            }
            1
        }
        _ => 0,
    }
}

fn file_hash(path: &[u8]) -> u64 {
    xxhash_rust::xxh64::xxh64(&path.to_ascii_lowercase(), 0)
}

fn file_value(path: &[u8]) -> Value {
    Value::Raw {
        kind: FIELD_FILE,
        bytes: file_hash(path).to_le_bytes().to_vec(),
    }
}

fn file_from_string(encoded: &[u8]) -> Value {
    file_value(encoded.get(2..).unwrap_or_default())
}

fn hash_from_string(encoded: &[u8], wide: bool) -> Value {
    let text = encoded.get(2..).unwrap_or_default().to_ascii_lowercase();
    let bytes = if wide {
        xxhash_rust::xxh3::xxh3_64(&text).to_le_bytes().to_vec()
    } else {
        prop_key_hash(&String::from_utf8_lossy(&text))
            .to_le_bytes()
            .to_vec()
    };
    Value::Raw {
        kind: FIELD_HASH,
        bytes,
    }
}

pub fn record_field_shapes(data: &[u8], shapes: &mut FieldShapes) -> Result<(), WadError> {
    for entry in parse_prop_file(data)?.entries {
        shapes.record(entry.class_hash, &parse_fields(&entry.body)?);
    }
    Ok(())
}

pub fn record_text_fields(data: &[u8], found: &mut HashSet<Owner>) -> Result<(), WadError> {
    for entry in parse_prop_file(data)?.entries {
        text_fields(entry.class_hash, &parse_fields(&entry.body)?, found);
    }
    Ok(())
}

pub fn to_current_types(
    data: &[u8],
    shapes: &FieldShapes,
    names: &[String],
) -> Result<Option<(Vec<u8>, usize)>, WadError> {
    if data.get(0..4) != Some(PROP_SIGNATURE.as_slice()) {
        return Ok(None);
    }
    let mut file = parse_prop_file(data)?;
    let mut objects = Vec::with_capacity(file.entries.len());
    for entry in &file.entries {
        objects.push((entry.class_hash, parse_fields(&entry.body)?));
    }
    let mut texts = Texts::default();
    if objects
        .iter()
        .any(|(class, fields)| shapes.needs_texts(*class, fields))
    {
        names.iter().for_each(|name| texts.add(name));
        objects
            .iter()
            .for_each(|(class, fields)| texts.add_all(*class, fields));
    }
    let mut retyped = 0;
    for (entry, (class, fields)) in file.entries.iter_mut().zip(&mut objects) {
        let changed = shapes.to_current_types(*class, fields, &texts);
        if changed > 0 {
            entry.body = write_fields(fields)?;
            retyped += changed;
        }
    }
    if retyped == 0 {
        return Ok(None);
    }
    Ok(Some((serialize_prop_file(&file)?, retyped)))
}
