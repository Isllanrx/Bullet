use super::*;

#[derive(Debug, Default)]
pub struct ModFiles {
    pub wads: Vec<PathBuf>,
    pub ignored: Vec<PathBuf>,
    pub unreadable: Vec<(PathBuf, std::io::Error)>,
}

impl ModFiles {
    fn collect(&mut self, dir: &Path) {
        let children = match listed(dir) {
            Ok(children) => children,
            Err(e) => {
                self.unreadable.push((dir.to_path_buf(), e));
                return;
            }
        };
        for path in children {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if ends_with_ci(name, ".wad.client") || ends_with_ci(name, ".wad") {
                self.wads.push(path);
            } else if path.is_dir() {
                self.collect(&path);
            } else {
                self.ignored.push(path);
            }
        }
    }
}

fn listed(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut children = std::fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    children.sort();
    Ok(children)
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
}

#[must_use]
pub fn mod_files(mod_dir: &Path) -> ModFiles {
    let mut found = ModFiles::default();
    let children = match listed(mod_dir) {
        Ok(children) => children,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return found,
        Err(e) => {
            found.unreadable.push((mod_dir.to_path_buf(), e));
            return found;
        }
    };
    for child in children.iter().filter(|p| p.is_dir()) {
        if named(child, "WAD") {
            found.collect(child);
        }
    }
    found.wads.extend(
        children
            .into_iter()
            .filter(|p| p.is_dir() && named(p, "RAW")),
    );
    found
}

#[must_use]
pub fn mod_wads(mod_dir: &Path) -> Vec<PathBuf> {
    let found = mod_files(mod_dir);
    if let Some((folder, e)) = found.unreadable.first() {
        warn!(
            mod_name = %mod_dir.file_name().unwrap_or_default().to_string_lossy(),
            unreadable = found.unreadable.len(),
            first = %folder.display(),
            error = %e,
            "Mod folders could not be listed; the WADs in them are not checked"
        );
    }
    found.wads
}

#[must_use]
pub fn mod_mount(wad: &Path) -> String {
    if named(wad, "RAW") {
        return mount_name("_RAW.wad.client");
    }
    mount_name(&wad.file_name().unwrap_or_default().to_string_lossy())
}

pub fn files_under(dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                stack.push(path);
            } else if kind.is_file()
                && let Ok(relative) = path.strip_prefix(dir)
            {
                out.push((relative.to_string_lossy().replace('\\', "/"), path));
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests;
