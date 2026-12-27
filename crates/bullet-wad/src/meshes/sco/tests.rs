use super::*;

const TRIANGLE: &str = "[ObjectBegin]\r\nName= quad\r\nCentralPoint= 1.0 2.0 3.0\r\nPivotPoint= 0 0 0\r\nVerts= 3\r\n-1.0 0.0 0.5\r\n2.0 0.0 0.5\r\n0.0 4.0 -0.5\r\nFaces= 1\r\n3\t   2    0    1\tlambert1            \t0.1 0.2 0.3 0.4 0.5 0.6\r\n[ObjectEnd]\r\n";

fn u32_at(scb: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(scb[at..at + 4].try_into().unwrap())
}

fn f32s_at<const N: usize>(scb: &[u8], at: usize) -> [f32; N] {
    std::array::from_fn(|i| f32::from_bits(u32_at(scb, at + 4 * i)))
}

#[test]
fn an_sco_mesh_becomes_the_binary_mesh_the_game_ships() {
    let scb = sco_to_scb(TRIANGLE.as_bytes()).unwrap();

    assert_eq!(&scb[..12], b"r3d2Mesh\x03\x00\x02\x00");
    assert_eq!(scb.len(), 180 + 3 * 12 + 12 + 100);
    assert_eq!(
        [u32_at(&scb, 140), u32_at(&scb, 144), u32_at(&scb, 148)],
        [3, 1, 2]
    );
    assert_eq!(f32s_at::<6>(&scb, 152), [-1.0, 0.0, -0.5, 3.0, 4.0, 1.0]);
    assert_eq!(u32_at(&scb, 176), 0);
    assert_eq!(f32s_at::<3>(&scb, 180), [-1.0, 0.0, 0.5]);
    assert_eq!(f32s_at::<3>(&scb, 216), [1.0, 2.0, 3.0]);
    let face = 228;
    assert_eq!(
        [
            u32_at(&scb, face),
            u32_at(&scb, face + 4),
            u32_at(&scb, face + 8)
        ],
        [2, 0, 1]
    );
    assert_eq!(&scb[face + 12..face + 21], b"lambert1\0");
    assert_eq!(
        f32s_at::<6>(&scb, face + 76),
        [0.1, 0.3, 0.5, 0.2, 0.4, 0.6]
    );
}

#[test]
fn a_mesh_that_cannot_be_read_is_a_typed_error() {
    let past_the_list = TRIANGLE.replace("2    0    1", "3    0    1");
    let short = TRIANGLE.replace("Verts= 3", "Verts= 4000000000");
    let empty = "[ObjectBegin]\nVerts= 0\nFaces= 0\n";
    for broken in [
        past_the_list.as_str(),
        short.as_str(),
        empty,
        "[ObjectBegin]\n",
        "r3d2Mesh",
    ] {
        assert!(
            matches!(sco_to_scb(broken.as_bytes()), Err(WadError::InvalidMesh(_))),
            "{broken:?}"
        );
    }
}
