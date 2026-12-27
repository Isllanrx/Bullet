use crate::error::WadError;

const SCO_SIGNATURE: &[u8] = b"[ObjectBegin]";
const SCB_VERSION: &[u8] = b"r3d2Mesh\x03\x00\x02\x00";
const SCB_FLAGS: u32 = 2;
const NAME_SIZE: usize = 128;
const MATERIAL_SIZE: usize = 64;
const FACE_TOKENS: usize = 11;

struct Face {
    indices: [u32; 3],
    material: [u8; MATERIAL_SIZE],
    uvs: [f32; 6],
}

#[must_use]
pub fn is_sco(payload: &[u8]) -> bool {
    payload.starts_with(SCO_SIGNATURE)
}

fn invalid(what: &'static str) -> WadError {
    WadError::InvalidMesh(what)
}

fn number<T: std::str::FromStr>(token: &str) -> Result<T, WadError> {
    token
        .trim()
        .parse()
        .map_err(|_| invalid("SCO holds a value that is not a number"))
}

fn point(text: &str) -> Result<[f32; 3], WadError> {
    let mut tokens = text.split_ascii_whitespace();
    let mut out = [0.0; 3];
    for value in &mut out {
        *value = number(tokens.next().ok_or_else(|| invalid("SCO point is short"))?)?;
    }
    Ok(out)
}

fn face(line: &str, vertex_count: usize) -> Result<Face, WadError> {
    let tokens: Vec<&str> = line.split_ascii_whitespace().collect();
    if tokens.len() != FACE_TOKENS || tokens[0] != "3" {
        return Err(invalid("SCO face is not a textured triangle"));
    }
    let mut indices = [0u32; 3];
    for (index, token) in indices.iter_mut().zip(&tokens[1..4]) {
        *index = number(token)?;
        if usize::try_from(*index).map_or(true, |i| i >= vertex_count) {
            return Err(invalid("SCO face points past the vertex list"));
        }
    }
    let mut material = [0u8; MATERIAL_SIZE];
    let name = tokens[4].as_bytes();
    let kept = name.len().min(MATERIAL_SIZE - 1);
    material[..kept].copy_from_slice(&name[..kept]);
    let mut uvs = [0.0; 6];
    for (uv, token) in uvs.iter_mut().zip(&tokens[5..]) {
        *uv = number(token)?;
    }
    Ok(Face {
        indices,
        material,
        uvs,
    })
}

fn count(text: &str) -> Result<u32, WadError> {
    number(text)
}

pub fn sco_to_scb(sco: &[u8]) -> Result<Vec<u8>, WadError> {
    if !is_sco(sco) {
        return Err(invalid("not an SCO mesh"));
    }
    let text = String::from_utf8_lossy(sco);
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut central = [0.0f32; 3];
    let vertex_count = loop {
        let line = lines
            .next()
            .ok_or_else(|| invalid("SCO has no vertex list"))?;
        if let Some(value) = line.strip_prefix("CentralPoint=") {
            central = point(value)?;
        }
        if let Some(value) = line.strip_prefix("Verts=") {
            break count(value)?;
        }
    };
    let mut vertices: Vec<[f32; 3]> = Vec::new();
    for _ in 0..vertex_count {
        let line = lines
            .next()
            .ok_or_else(|| invalid("SCO vertex list is short"))?;
        vertices.push(point(line)?);
    }
    let face_count = lines
        .next()
        .and_then(|line| line.strip_prefix("Faces="))
        .ok_or_else(|| invalid("SCO has no face list"))
        .and_then(count)?;
    let mut faces = Vec::new();
    for _ in 0..face_count {
        let line = lines
            .next()
            .ok_or_else(|| invalid("SCO face list is short"))?;
        faces.push(face(line, vertices.len())?);
    }
    let (mut min, mut max) = match vertices.first() {
        Some(&first) => (first, first),
        None => return Err(invalid("SCO mesh is empty")),
    };
    for vertex in &vertices {
        for axis in 0..3 {
            min[axis] = min[axis].min(vertex[axis]);
            max[axis] = max[axis].max(vertex[axis]);
        }
    }

    let mut scb = SCB_VERSION.to_vec();
    scb.resize(scb.len() + NAME_SIZE, 0);
    for value in [vertex_count, face_count, SCB_FLAGS] {
        scb.extend_from_slice(&value.to_le_bytes());
    }
    let size = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    for value in min.iter().chain(&size) {
        scb.extend_from_slice(&value.to_le_bytes());
    }
    scb.extend_from_slice(&0u32.to_le_bytes());
    for value in vertices.iter().chain([&central]).flatten() {
        scb.extend_from_slice(&value.to_le_bytes());
    }
    for face in &faces {
        for index in face.indices {
            scb.extend_from_slice(&index.to_le_bytes());
        }
        scb.extend_from_slice(&face.material);
        let [u0, v0, u1, v1, u2, v2] = face.uvs;
        for value in [u0, u1, u2, v0, v1, v2] {
            scb.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(scb)
}

#[cfg(test)]
mod tests;
