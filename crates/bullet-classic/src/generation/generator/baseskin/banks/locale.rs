use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bullet_wad::hash::wad_path_hash;
use bullet_wad::wad::WadFile;
use tracing::{debug, warn};

use super::super::units::write_bank_asset;
use super::{LoadedBank, ParsedEventBank, is_locale_segment, localized_bank_path};
use crate::error::ClassicError;
use crate::sound_bank::wwise_id;

pub(crate) struct LocaleWadSlot {
    path: PathBuf,
    locale: String,
    opened: Option<Option<WadFile>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MissKind {
    Corrupt,
    LocalizedCorrupt,
    Unreadable,
    NotFound,
}

impl MissKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Corrupt => "corrupt",
            Self::LocalizedCorrupt => "localized_corrupt",
            Self::Unreadable => "unreadable",
            Self::NotFound => "not_found",
        }
    }
}

const MISSES_SHOWN: usize = 10;

#[derive(Default)]
pub(crate) struct BankMisses {
    corrupt: usize,
    unreadable: usize,
    not_found: usize,
    locale_wads: usize,
    first: Option<(String, MissKind, Option<String>)>,
    missed: Vec<String>,
}

impl BankMisses {
    fn note(&mut self, bank_path: &str, kind: MissKind, error: Option<String>) {
        match kind {
            MissKind::Corrupt | MissKind::LocalizedCorrupt => self.corrupt += 1,
            MissKind::Unreadable => self.unreadable += 1,
            MissKind::NotFound => self.not_found += 1,
        }
        if self.missed.len() < MISSES_SHOWN {
            self.missed.push(format!("{bank_path} ({})", kind.as_str()));
        }
        if self.first.is_none() {
            self.first = Some((bank_path.to_owned(), kind, error));
        }
    }

    pub(crate) fn report(&self, loaded: usize) {
        let Some((bank, kind, error)) = &self.first else {
            return;
        };
        warn!(
            bank = %bank,
            reason = kind.as_str(),
            error = error.as_deref().unwrap_or("none"),
            corrupt = self.corrupt,
            unreadable = self.unreadable,
            not_found = self.not_found,
            loaded,
            locale_wads = self.locale_wads,
            banks = ?self.missed,
            "Sound banks not loaded; their sounds are not aliased to the base skin"
        );
    }
}

fn noted<T, E: std::fmt::Display>(
    read: Result<Option<T>, E>,
    failure: &mut Option<String>,
) -> Option<T> {
    read.unwrap_or_else(|e| {
        failure.get_or_insert(e.to_string());
        None
    })
}

pub(crate) fn load_bank(
    main_wad: &WadFile,
    wad_root: &Path,
    locale_wads: &mut Option<Vec<LocaleWadSlot>>,
    bank_path: &str,
    misses: &mut BankMisses,
) -> Option<LoadedBank> {
    let lower = bank_path.to_ascii_lowercase();
    let local = wad_root.join(&lower);
    let mut failure = None;
    let direct = if local.is_file() {
        noted(std::fs::read(&local).map(Some), &mut failure)
    } else {
        noted(main_wad.read(wad_path_hash(&lower)), &mut failure)
    };
    if let Some(bytes) = direct {
        return match ParsedEventBank::parse_bytes(&bytes) {
            Ok(bank) => Some(LoadedBank {
                path: bank_path.to_owned(),
                localized: false,
                bank,
            }),
            Err(e) => {
                misses.note(bank_path, MissKind::Corrupt, Some(e.to_string()));
                None
            }
        };
    }
    let hash = wad_path_hash(&lower);
    let slots = locale_wads.get_or_insert_with(|| discover_locale_wad_paths(main_wad.path()));
    let mut corrupt = None;
    for slot in slots.iter_mut() {
        let Some(lwad) = slot
            .opened
            .get_or_insert_with(|| match WadFile::open(&slot.path) {
                Ok(wad) => Some(wad),
                Err(e) => {
                    debug!(wad = %slot.path.display(), error = %e, "Locale archive unreadable while looking for sound banks");
                    None
                }
            })
            .as_ref()
        else {
            continue;
        };
        let alt = localized_bank_path(&lower, &slot.locale).map(|p| wad_path_hash(&p));
        let raw = noted(lwad.read(hash), &mut failure)
            .or_else(|| alt.and_then(|h| noted(lwad.read(h), &mut failure)));
        if let Some(bytes) = raw {
            match ParsedEventBank::parse_bytes(&bytes) {
                Ok(bank) => {
                    return Some(LoadedBank {
                        path: bank_path.to_owned(),
                        localized: true,
                        bank,
                    });
                }
                Err(e) => {
                    corrupt.get_or_insert(e.to_string());
                }
            }
        }
    }
    misses.locale_wads = slots.len();
    match (corrupt, failure) {
        (Some(error), _) => misses.note(bank_path, MissKind::LocalizedCorrupt, Some(error)),
        (None, Some(error)) => misses.note(bank_path, MissKind::Unreadable, Some(error)),
        (None, None) => misses.note(bank_path, MissKind::NotFound, None),
    }
    None
}

pub(crate) fn write_sidecar(
    source: &LoadedBank,
    sidecar: &str,
    pairs: &[(u32, u32)],
    wad_root: &Path,
    shipped: &mut BTreeMap<String, String>,
) -> Result<bool, ClassicError> {
    let stem = Path::new(sidecar)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(sidecar);
    let existing = match std::fs::read(wad_root.join(sidecar.to_ascii_lowercase())) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            warn!(sidecar, error = %e, "Generated voice sidecar unreadable; it is rebuilt from the source bank alone");
            None
        }
    };
    match source
        .bank
        .extract_sidecar(wwise_id(stem), pairs, existing.as_deref())
    {
        Ok(bytes) => {
            write_bank_asset(wad_root, sidecar, &bytes, shipped)?;
            Ok(true)
        }
        Err(e) => {
            warn!(
                bank = %source.path,
                sidecar,
                events = pairs.len(),
                error = %e,
                "Voice sidecar bank not extracted; these voice lines are not aliased to the base skin"
            );
            Ok(false)
        }
    }
}

fn discover_locale_wad_paths(main_path: &Path) -> Vec<LocaleWadSlot> {
    let Some(dir) = main_path.parent() else {
        return Vec::new();
    };
    let Some(stem) = main_path
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|n| n.strip_suffix(".wad.client"))
    else {
        return Vec::new();
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            debug!(folder = %dir.display(), error = %e, "Champion archives folder unreadable while looking for locale archives");
            return Vec::new();
        }
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|p| {
            let locale = p
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|n| n.strip_prefix(stem))
                .and_then(|r| r.strip_prefix('.'))
                .and_then(|r| r.strip_suffix(".wad.client"))
                .filter(|l| is_locale_segment(l))?
                .to_owned();
            Some(LocaleWadSlot {
                path: p,
                locale,
                opened: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_misses_are_counted_by_kind_and_the_first_is_kept() {
        let mut misses = BankMisses::default();
        misses.note("a.bnk", MissKind::NotFound, None);
        misses.note("b.bnk", MissKind::LocalizedCorrupt, Some("bad".into()));
        misses.note("c.bnk", MissKind::Corrupt, Some("bad".into()));
        misses.note("d.bnk", MissKind::Unreadable, Some("io".into()));
        assert_eq!(
            (misses.not_found, misses.corrupt, misses.unreadable),
            (1, 2, 1)
        );
        let first = misses
            .first
            .as_ref()
            .map(|(bank, kind, _)| (bank.as_str(), *kind));
        assert_eq!(first, Some(("a.bnk", MissKind::NotFound)));
        assert_eq!(
            misses.missed,
            [
                "a.bnk (not_found)",
                "b.bnk (localized_corrupt)",
                "c.bnk (corrupt)",
                "d.bnk (unreadable)"
            ]
        );
    }

    #[test]
    fn bank_misses_name_at_most_ten_banks_and_count_them_all() {
        let mut misses = BankMisses::default();
        for i in 0..12 {
            misses.note(&format!("bank{i}.bnk"), MissKind::NotFound, None);
        }
        assert_eq!(misses.not_found, 12);
        assert_eq!(misses.missed.len(), MISSES_SHOWN);
        assert_eq!(misses.missed[9], "bank9.bnk (not_found)");
    }
}
