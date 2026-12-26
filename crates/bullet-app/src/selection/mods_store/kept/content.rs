use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Content {
    pub bytes: u64,
    pub stamp: u64,
}

pub fn content_of(path: &Path) -> std::io::Result<Content> {
    let mut files = Vec::new();
    let mut pending = vec![(path.to_path_buf(), std::fs::metadata(path)?)];
    while let Some((next, meta)) = pending.pop() {
        if meta.is_dir() {
            for entry in std::fs::read_dir(&next)? {
                let entry = entry?;
                pending.push((entry.path(), entry.metadata()?));
            }
        } else if meta.is_file() {
            let modified = meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos());
            let relative = next.strip_prefix(path).unwrap_or(&next).to_path_buf();
            files.push((relative, meta.len(), modified));
        }
    }
    files.sort();
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    Ok(Content {
        bytes: files.iter().map(|(_, len, _)| len).sum(),
        stamp: hasher.finish(),
    })
}
