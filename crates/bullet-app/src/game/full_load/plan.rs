use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bullet_wad::wad::{WAD_ENTRY_SIZE, WAD_HEADER_SIZE};

use super::policy::MIB;

pub const TOC_ESTIMATE_BYTES: u64 = 2 * MIB;
pub const MAX_CHAMPIONS: usize = 3;

const FINAL: &str = "DATA/FINAL";
const SHIPPING: &str = "DATA/FINAL/Maps/Shipping";
const SCANNED_DIRS: [&str; 6] = [
    "",
    FINAL,
    "DATA/FINAL/Localized",
    SHIPPING,
    "DATA/FINAL/Shaders",
    "DATA/FINAL/Champions",
];
const TOC_LENDERS: [&str; 7] = [
    "DATA/FINAL/Global.wad.client",
    "DATA/FINAL/UI.wad.client",
    "DATA/FINAL/Bootstrap.windows.wad.client",
    "DATA/FINAL/Maps/Shipping/Map11.wad.client",
    "DATA/FINAL/Maps/Shipping/Map12.wad.client",
    "DATA/FINAL/Maps/Shipping/Map30.wad.client",
    "DATA/FINAL/Maps/Shipping/Map453.wad.client",
];
const BOOT_FILES: [&str; 6] = [
    "League of Legends.exe",
    "DATA/FINAL/Bootstrap.windows.wad.client",
    "DATA/FINAL/DATA.wad.client",
    "DATA/FINAL/ShaderCache.dx11.wad.client",
    "DATA/FINAL/Shaders/Shaders.wad.client",
    "DATA/FINAL/Scripts.wad.client",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanEntry {
    pub rel: String,
    pub size: u64,
    pub toc_only: bool,
}

impl PlanEntry {
    #[must_use]
    pub fn cost(&self) -> u64 {
        if self.toc_only {
            self.size.min(TOC_ESTIMATE_BYTES)
        } else {
            self.size
        }
    }

    #[must_use]
    pub fn same_file(&self, other: &Self) -> bool {
        self.rel.eq_ignore_ascii_case(&other.rel)
    }

    #[must_use]
    pub fn path(&self, game_dir: &Path) -> PathBuf {
        self.rel
            .split('/')
            .fold(game_dir.to_path_buf(), |path, part| path.join(part))
    }
}

#[derive(Debug, Default, Clone)]
pub struct Listing {
    files: HashMap<String, (String, u64)>,
}

impl Listing {
    #[must_use]
    pub fn from_files(files: impl IntoIterator<Item = (String, u64)>) -> Self {
        let files = files
            .into_iter()
            .map(|(rel, size)| (rel.to_ascii_lowercase(), (rel, size)))
            .collect();
        Self { files }
    }

    #[must_use]
    pub fn scan(game_dir: &Path) -> Self {
        let mut found = Vec::new();
        for dir in SCANNED_DIRS {
            let folder = dir
                .split('/')
                .filter(|part| !part.is_empty())
                .fold(game_dir.to_path_buf(), |path, part| path.join(part));
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                if meta.is_file() {
                    let rel = if dir.is_empty() {
                        name
                    } else {
                        format!("{dir}/{name}")
                    };
                    found.push((rel, meta.len()));
                }
            }
        }
        Self::from_files(found)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    fn get(&self, rel: &str) -> Option<(String, u64)> {
        self.files.get(&rel.to_ascii_lowercase()).cloned()
    }

    fn in_dir(&self, dir: &str) -> Vec<(String, String, u64)> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{}/", dir.to_ascii_lowercase())
        };
        let mut matched: Vec<(String, String, u64)> = self
            .files
            .iter()
            .filter_map(|(lower, (rel, size))| {
                let name = lower.strip_prefix(&prefix)?;
                (!name.contains('/')).then(|| (name.to_owned(), rel.clone(), *size))
            })
            .collect();
        matched.sort();
        matched
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PlanInput<'a> {
    pub map_id: u32,
    pub locale: Option<&'a str>,
    pub champions: &'a [String],
}

struct Planner<'a> {
    listing: &'a Listing,
    locale: Option<String>,
    seen: HashSet<(String, bool)>,
    out: Vec<PlanEntry>,
}

impl Planner<'_> {
    fn push(&mut self, rel: &str, size: u64, toc_only: bool) {
        if size > 0 && self.seen.insert((rel.to_ascii_lowercase(), toc_only)) {
            self.out.push(PlanEntry {
                rel: rel.to_owned(),
                size,
                toc_only,
            });
        }
    }

    fn file(&mut self, rel: &str, toc_only: bool) {
        if let Some((actual, size)) = self.listing.get(rel) {
            self.push(&actual, size, toc_only);
        }
    }

    fn variants(&mut self, dir: &str, stem: &str) {
        let stem = stem.to_ascii_lowercase();
        for (name, rel, size) in self.listing.in_dir(dir) {
            let Some(segment) = name
                .strip_prefix(&format!("{stem}."))
                .and_then(|rest| rest.strip_suffix(".wad.client"))
            else {
                continue;
            };
            let wanted = match &self.locale {
                Some(locale) => segment == locale,
                None => is_locale(segment),
            };
            if wanted {
                self.push(&rel, size, false);
            }
        }
    }

    fn family(&mut self, dir: &str, stem: &str) {
        self.file(&format!("{dir}/{stem}.wad.client"), false);
        self.variants(dir, stem);
    }
}

fn is_locale(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 5
        && bytes[2] == b'_'
        && bytes[..2].iter().all(u8::is_ascii_alphabetic)
        && bytes[3..].iter().all(u8::is_ascii_alphabetic)
}

#[must_use]
pub fn plan(listing: &Listing, input: &PlanInput<'_>) -> Vec<PlanEntry> {
    let mut planner = Planner {
        listing,
        locale: input
            .locale
            .map(str::to_ascii_lowercase)
            .filter(|locale| is_locale(locale)),
        seen: HashSet::new(),
        out: Vec::new(),
    };
    planner.family(SHIPPING, &format!("Map{}", input.map_id));
    planner.family(SHIPPING, "Common");
    planner.file(&format!("{FINAL}/Global.wad.client"), false);
    planner.variants("DATA/FINAL/Localized", "Global");
    planner.family(FINAL, "UI");
    if input.map_id == 22 {
        planner.file(&format!("{FINAL}/Companions.wad.client"), false);
        planner.file(&format!("{FINAL}/TFTCommon.wad.client"), false);
    }
    for lender in TOC_LENDERS {
        planner.file(lender, true);
    }
    for champion in input.champions.iter().take(MAX_CHAMPIONS) {
        planner.family("DATA/FINAL/Champions", champion);
    }
    planner.file(BOOT_FILES[0], false);
    for (name, rel, size) in listing.in_dir("") {
        if name.ends_with(".dll") {
            planner.push(&rel, size, false);
        }
    }
    for rel in &BOOT_FILES[1..] {
        planner.file(rel, false);
    }
    planner.out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TocError {
    #[error("the WAD header is truncated at {0} bytes")]
    Truncated(usize),
    #[error("the file is not a WAD v3 archive")]
    NotWad,
}

pub fn toc_prefix_len(header: &[u8]) -> Result<u64, TocError> {
    let Some(head) = header.get(..WAD_HEADER_SIZE) else {
        return Err(TocError::Truncated(header.len()));
    };
    if &head[..2] != b"RW" || head[2] != 3 {
        return Err(TocError::NotWad);
    }
    let count = u32::from_le_bytes([head[268], head[269], head[270], head[271]]);
    Ok(WAD_HEADER_SIZE as u64 + u64::from(count) * WAD_ENTRY_SIZE as u64)
}
