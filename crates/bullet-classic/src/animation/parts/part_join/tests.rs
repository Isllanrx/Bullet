use bullet_wad::prop::{PropEntry, PropFile, serialize_prop_file};

use super::*;
use crate::gear_toggle::{hash_list, hash_value, named, pointer};
use crate::mesh::skinned_mesh::tests::mesh;

fn text(value: &str) -> Value {
    let mut bytes = u16::try_from(value.len())
        .expect("len")
        .to_le_bytes()
        .to_vec();
    bytes.extend_from_slice(value.as_bytes());
    Value::Raw {
        kind: FIELD_STRING,
        bytes,
    }
}

fn overrides(looks: &[(&str, u32)]) -> Value {
    let items = looks
        .iter()
        .map(|(part, material)| {
            pointer(
                "SkinMeshDataProperties_MaterialOverride",
                vec![
                    named("submesh", text(part)),
                    named("material", hash_value(*material)),
                ],
            )
        })
        .collect();
    Value::List {
        kind: 0x80,
        element: 0x82,
        items,
    }
}

fn uses(fields: Vec<Field>) -> PartUses {
    let bin = serialize_prop_file(&PropFile {
        version: 3,
        links: Vec::new(),
        entries: vec![PropEntry {
            class_hash: 1,
            key_hash: 2,
            body: tree::write_fields(&fields).expect("body"),
        }],
    })
    .expect("bin");
    let mut uses = PartUses::default();
    uses.add(&bin).expect("uses");
    uses
}

#[test]
fn parts_in_the_same_lists_with_the_same_material_are_always_together() {
    let uses = uses(vec![
        named("initialSubmeshToHide", text("LegL LegR,Horn")),
        named("show", hash_list(&[h("LegL"), h("LegR")])),
        named("materialOverride", overrides(&[("LegL", 7), ("LegR", 7)])),
    ]);
    assert!(uses.always_together(h("LegL"), h("LegR")));
    assert!(!uses.always_together(h("LegL"), h("Horn")), "one list");
}

#[test]
fn a_part_used_on_its_own_or_with_another_material_is_not_joined() {
    let alone = uses(vec![named("part", hash_value(h("LegR")))]);
    assert!(!alone.always_together(h("LegL"), h("LegR")));
    let named_alone = uses(vec![named("part", text("LegL"))]);
    assert!(!named_alone.always_together(h("LegL"), h("LegR")));
    for looks in [&[("LegL", 7), ("LegR", 8)][..], &[("LegL", 7)][..]] {
        let uses = uses(vec![named("materialOverride", overrides(looks))]);
        assert!(!uses.always_together(h("LegL"), h("LegR")));
    }
}

#[test]
fn joined_parts_draw_the_same_triangles() {
    let original = mesh(
        &[("Body", 2), ("LegL", 1), ("LegR", 3), ("Horn", 1)],
        true,
        0,
    );
    let skn = skinned_mesh::write(&original).expect("skn");
    let legs = |a: &str, b: &str| a.starts_with("Leg") && b.starts_with("Leg");
    let joined = join_parts(&skn, 1, legs).expect("mesh").expect("joined");
    let out = skinned_mesh::parse(&joined.mesh).expect("parse");
    assert_eq!(joined.parts, ["LegR"]);
    let names: Vec<&str> = out.submeshes.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Body", "LegL", "Horn"]);
    assert_eq!(out.indices, original.indices);
    assert_eq!(out.vertices, original.vertices);
    let leg = &out.submeshes[1];
    assert_eq!((leg.first_index, leg.index_count), (6, 12));
    assert_eq!((leg.first_vertex, leg.vertex_count), (6, 12));
    assert_eq!(join_parts(&skn, 2, legs).expect("mesh"), None, "too few");
}

#[test]
fn indices_counted_from_the_part_follow_the_part_they_join() {
    let mut original = mesh(&[("LegL", 1), ("LegR", 2)], false, 0);
    original.flags = skinned_mesh::RELATIVE_INDICES_FLAG;
    original.indices = vec![0, 1, 2, 0, 1, 2, 3, 4, 5];
    let skn = skinned_mesh::write(&original).expect("skn");
    let joined = join_parts(&skn, 1, |_, _| true)
        .expect("mesh")
        .expect("joined");
    let out = skinned_mesh::parse(&joined.mesh).expect("parse");
    assert_eq!(out.indices, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
    out.validate_submesh_indices().expect("indices in the part");
}
