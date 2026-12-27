use std::collections::{BTreeMap, BTreeSet};

use bullet_wad::prop::parse_prop_file;
use bullet_wad::prop::tree::{self, Field, Value};

use crate::error::ClassicError;
use crate::gear_toggle::{bin_error, h};
use crate::skinned_mesh::{self, SkinnedMesh};

const FIELD_STRING: u8 = 16;
const HIDE_ONLY: [&str; 5] = [
    "initialSubmeshToHide",
    "submeshRenderOrder",
    "mHideSubmeshList",
    "SubmeshesToHide",
    "mCharacterSubmeshesToHide",
];

#[derive(Debug, Default)]
pub struct PartUses {
    lists: Vec<BTreeSet<u32>>,
    alone: BTreeSet<u32>,
    looks: Vec<BTreeMap<u32, Vec<Field>>>,
    drawn: BTreeSet<u32>,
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

fn drawn_in(fields: &[Field], out: &mut BTreeSet<u32>) {
    for field in fields {
        if field.name != h("materialOverride") && HIDE_ONLY.iter().all(|n| field.name != h(n)) {
            drawn_by(&field.value, out);
        }
    }
}

fn drawn_by(value: &Value, out: &mut BTreeSet<u32>) {
    match value {
        Value::Raw { .. } => out.extend(names_in(value)),
        Value::List { items, .. } => items.iter().for_each(|item| drawn_by(item, out)),
        Value::Struct { fields, .. } => drawn_in(fields, out),
        Value::Optional { value, .. } => value.iter().for_each(|v| drawn_by(v, out)),
        Value::Map { entries, .. } => entries.iter().for_each(|(key, value)| {
            drawn_by(key, out);
            drawn_by(value, out);
        }),
    }
}

impl PartUses {
    pub fn add(&mut self, bin: &[u8]) -> Result<(), ClassicError> {
        for entry in parse_prop_file(bin).map_err(bin_error)?.entries {
            let fields = tree::parse_fields(&entry.body).map_err(bin_error)?;
            drawn_in(&fields, &mut self.drawn);
            self.add_fields(&fields);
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
    pub fn never_drawn(&self, part: u32) -> bool {
        !self.drawn.contains(&part)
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

pub struct PartRules<C, T, U> {
    pub copies: C,
    pub together: T,
    pub unseen: U,
}

fn regroup(mesh: &SkinnedMesh, groups: &[Vec<usize>]) -> Option<SkinnedMesh> {
    if mesh.flags & skinned_mesh::BONE_PALETTES_FLAG != 0 {
        return None;
    }
    let relative = mesh.uses_relative_indices();
    let size = mesh.vertex_size;
    let mut out = mesh.clone();
    out.submeshes.clear();
    out.indices.clear();
    out.vertices.clear();
    for group in groups {
        let first_vertex = u32::try_from(out.vertices.len() / size).ok()?;
        let first_index = u32::try_from(out.indices.len()).ok()?;
        let mut vertex_count = 0u32;
        for member in group {
            let part = mesh.submeshes.get(*member)?;
            let start = (part.first_vertex as usize).checked_mul(size)?;
            let len = (part.vertex_count as usize).checked_mul(size)?;
            out.vertices
                .extend_from_slice(mesh.vertices.get(start..start.checked_add(len)?)?);
            let start = part.first_index as usize;
            let end = start.checked_add(part.index_count as usize)?;
            for index in mesh.indices.get(start..end)? {
                let own = if relative { 0 } else { part.first_vertex };
                let local = u32::from(*index).checked_sub(own)?;
                if local >= part.vertex_count {
                    return None;
                }
                let base = if relative { 0 } else { first_vertex };
                let moved = base.checked_add(vertex_count)?.checked_add(local)?;
                out.indices.push(u16::try_from(moved).ok()?);
            }
            vertex_count = vertex_count.checked_add(part.vertex_count)?;
        }
        out.submeshes.push(skinned_mesh::Submesh {
            name: mesh.submeshes.get(*group.first()?)?.name.clone(),
            first_vertex,
            vertex_count,
            first_index,
            index_count: u32::try_from(out.indices.len()).ok()? - first_index,
        });
    }
    Some(out)
}

pub fn join_parts<C, T, U>(
    skn: &[u8],
    wanted: usize,
    rules: &PartRules<C, T, U>,
) -> Result<Option<Joined>, ClassicError>
where
    C: Fn(&str) -> usize,
    T: Fn(&str, &str) -> bool,
    U: Fn(&str) -> bool,
{
    let mut mesh = skinned_mesh::parse(skn)?;
    let mut parts = Vec::with_capacity(wanted);
    let mut freed = 0;
    let uncopied = |a: &str, b: &str| {
        (rules.copies)(a) == 0 && (rules.copies)(b) == 0 && (rules.together)(a, b)
    };
    while freed < wanted {
        let Some(name) = join_next(&mut mesh, &uncopied) else {
            break;
        };
        parts.push(name);
        freed += 1;
    }
    if freed < wanted {
        let name = |part: usize| mesh.submeshes.get(part).map_or("", |p| p.name.as_str());
        let mut groups: Vec<Vec<usize>> = (0..mesh.submeshes.len()).map(|p| vec![p]).collect();
        let mut at = 0;
        while freed < wanted && at < groups.len() {
            let kept = name(groups[at][0]);
            let twin = (at + 1..groups.len()).find(|other| {
                let other = name(groups[*other][0]);
                (rules.copies)(kept) == (rules.copies)(other) && (rules.together)(kept, other)
            });
            match twin {
                Some(other) => {
                    let joined = groups.remove(other);
                    let gone = name(joined[0]);
                    freed += 1 + (rules.copies)(gone);
                    parts.push(gone.to_owned());
                    groups[at].extend(joined);
                }
                None => at += 1,
            }
        }
        let mut at = groups.len();
        while freed < wanted && at > 0 {
            at -= 1;
            let gone = name(groups[at][0]);
            if groups[at].len() == 1 && (rules.unseen)(gone) {
                freed += 1 + (rules.copies)(gone);
                parts.push(gone.to_owned());
                groups.remove(at);
            }
        }
        let Some(regrouped) = regroup(&mesh, &groups) else {
            return Ok(None);
        };
        mesh = regrouped;
    }
    if freed < wanted {
        return Ok(None);
    }
    let mesh = skinned_mesh::write(&mesh)?;
    Ok(Some(Joined { mesh, parts }))
}

#[cfg(test)]
mod tests;
