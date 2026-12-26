use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree::{self, Field, Value};

use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, h};
use crate::skinned_mesh::{self, SkinnedMesh};

const FIELD_STRING: u8 = 16;

#[derive(Debug, Default)]
pub struct PartUses {
    lists: Vec<BTreeSet<u32>>,
    alone: BTreeSet<u32>,
    looks: Vec<BTreeMap<u32, Vec<Field>>>,
}

fn names_in(value: &Value) -> Vec<u32> {
    match value {
        Value::Raw { kind, bytes } if *kind == FIELD_STRING => {
            String::from_utf8_lossy(bytes.get(2..).unwrap_or_default())
                .split(|c: char| c.is_whitespace() || matches!(c, ',' | '|' | ':'))
                .filter(|name| !name.is_empty())
                .map(h)
                .collect()
        }
        _ => value.as_u32().into_iter().collect(),
    }
}

impl PartUses {
    pub fn add(&mut self, bin: &[u8]) -> Result<(), ClassicError> {
        for entry in parse_prop_file(bin).map_err(bin_error)?.entries {
            self.add_fields(&tree::parse_fields(&entry.body).map_err(bin_error)?);
        }
        Ok(())
    }

    fn add_fields(&mut self, fields: &[Field]) {
        for field in fields {
            match field.value.items() {
                Some(items) if field.name == h("materialOverride") => self.add_looks(items),
                _ => self.add_value(&field.value),
            }
        }
    }

    fn add_looks(&mut self, overrides: &[Value]) {
        let mut looks = BTreeMap::new();
        for fields in overrides.iter().filter_map(Value::fields) {
            let part = tree::field(fields, h("submesh")).map(names_in);
            let mut look = fields.to_vec();
            look.retain(|f| f.name != h("submesh"));
            for name in part.unwrap_or_default() {
                looks.insert(name, look.clone());
            }
        }
        self.looks.push(looks);
    }

    fn add_value(&mut self, value: &Value) {
        match value {
            Value::Raw { .. } => match names_in(value).as_slice() {
                [name] => {
                    self.alone.insert(*name);
                }
                names => self.lists.push(names.iter().copied().collect()),
            },
            Value::List { items, .. } => {
                let (raw, nested): (Vec<_>, Vec<_>) =
                    items.iter().partition(|v| matches!(v, Value::Raw { .. }));
                self.lists
                    .push(raw.into_iter().flat_map(names_in).collect());
                nested.into_iter().for_each(|v| self.add_value(v));
            }
            Value::Struct { fields, .. } => self.add_fields(fields),
            Value::Optional { value, .. } => value.iter().for_each(|v| self.add_value(v)),
            Value::Map { entries, .. } => entries.iter().for_each(|(key, value)| {
                self.add_value(key);
                self.add_value(value);
            }),
        }
    }

    #[must_use]
    pub fn always_together(&self, a: u32, b: u32) -> bool {
        !self.alone.contains(&a)
            && !self.alone.contains(&b)
            && self.lists.iter().all(|l| l.contains(&a) == l.contains(&b))
            && self.looks.iter().all(|l| l.get(&a) == l.get(&b))
    }
}

fn join_next(mesh: &mut SkinnedMesh, together: &impl Fn(&str, &str) -> bool) -> Option<String> {
    let relative = mesh.uses_relative_indices();
    let at = mesh.submeshes.windows(2).position(|pair| {
        let (a, b) = (&pair[0], &pair[1]);
        a.first_vertex.checked_add(a.vertex_count) == Some(b.first_vertex)
            && a.first_index.checked_add(a.index_count) == Some(b.first_index)
            && (!relative || a.vertex_count.saturating_add(b.vertex_count) <= 1 << 16)
            && together(&a.name, &b.name)
    })?;
    let joined = mesh.submeshes.remove(at + 1);
    let kept = &mut mesh.submeshes[at];
    if relative {
        let shift = u16::try_from(kept.vertex_count).ok()?;
        let start = joined.first_index as usize;
        for index in mesh
            .indices
            .get_mut(start..start + joined.index_count as usize)?
        {
            *index = index.checked_add(shift)?;
        }
    }
    kept.vertex_count += joined.vertex_count;
    kept.index_count += joined.index_count;
    Some(joined.name)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Joined {
    pub mesh: Vec<u8>,
    pub parts: Vec<String>,
}

pub fn join_parts(
    skn: &[u8],
    wanted: usize,
    together: impl Fn(&str, &str) -> bool,
) -> Result<Option<Joined>, ClassicError> {
    let mut mesh = skinned_mesh::parse(skn)?;
    let mut parts = Vec::with_capacity(wanted);
    while parts.len() < wanted {
        let Some(name) = join_next(&mut mesh, &together) else {
            return Ok(None);
        };
        parts.push(name);
    }
    let mesh = skinned_mesh::write(&mesh)?;
    Ok(Some(Joined { mesh, parts }))
}

#[cfg(test)]
mod tests;
