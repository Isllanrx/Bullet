use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportRefusal {
    UnsupportedExtension,
    NotAModPackage(String),
    NoManifest,
    NoContent,

    NoChampion,
    Io(String),
}

impl std::fmt::Display for ImportRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedExtension => {
                write!(f, "only .fantome, .zip and .modpkg mods can be imported")
            }
            Self::NotAModPackage(e) => write!(f, "not a mod package: {e}"),
            Self::NoManifest => write!(f, "missing META/info.json manifest"),
            Self::NoContent => write!(f, "the package has no WAD/ or RAW/ content"),
            Self::NoChampion => write!(
                f,
                "the package does not say which champion it is for and no champion is selected"
            ),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl ImportRefusal {
    #[must_use]
    pub fn describe(&self, text: &bullet_platform::i18n::Text) -> String {
        use bullet_platform::i18n::fill;
        match self {
            Self::UnsupportedExtension => text.import_unsupported_extension.to_owned(),
            Self::NotAModPackage(e) => fill(text.import_not_a_mod, "error", e),
            Self::NoManifest => text.import_no_manifest.to_owned(),
            Self::NoContent => text.import_no_content.to_owned(),
            Self::NoChampion => text.import_no_champion.to_owned(),
            Self::Io(e) => fill(text.import_io_error, "error", e),
        }
    }
}

pub(super) const IMPORT_NAME_MAX: usize = 60;

pub fn import_archive(
    own_root: &Path,
    category: ModCategory,
    champion_id: Option<ChampionId>,
    source: &Path,
) -> Result<PathBuf, ImportRefusal> {
    let extension = source
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|e| e == "fantome" || e == "zip" || e == "modpkg")
        .ok_or(ImportRefusal::UnsupportedExtension)?;

    let open = || {
        std::fs::File::open(source)
            .map_err(|e| ImportRefusal::Io(format!("cannot open the file: {e}")))
    };
    let modpkg = extension == "modpkg";
    if modpkg {
        let package =
            read_modpkg(source).map_err(|e| ImportRefusal::NotAModPackage(e.to_string()))?;
        if package.wad_names().is_empty() {
            return Err(ImportRefusal::NoContent);
        }
    } else {
        let archive = open()?;
        let shape = tracing::info_span!("mod_archive", path = %source.display())
            .in_scope(|| bullet_wad::fantome::mod_archive_shape(archive))
            .map_err(|e| ImportRefusal::NotAModPackage(e.to_string()))?;
        if !shape.manifest {
            return Err(ImportRefusal::NoManifest);
        }
        if !shape.content {
            return Err(ImportRefusal::NoContent);
        }
    }

    let mut dir = own_root.join(category.folder());
    if category == ModCategory::Skin {
        let names_a_champion = modpkg
            || bullet_wad::fantome::wad_names_in_archive(std::io::BufReader::new(open()?))
                .map(|names| !names.is_empty())
                .inspect_err(|e| {
                    warn!(source = %source.display(), error = %e, "The archive's WAD names could not be listed; the import asks for the champion");
                })
                .unwrap_or(false);
        if !names_a_champion {
            let champion = champion_id.ok_or(ImportRefusal::NoChampion)?;
            dir = dir.join(champion.to_string());
        }
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| ImportRefusal::Io(format!("cannot create {}: {e}", dir.display())))?;

    let stem = mod_stem(
        source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default(),
    );
    let destination = (1..)
        .map(|n| {
            let name = if n == 1 {
                format!("{stem}.{extension}")
            } else {
                format!("{stem} ({n}).{extension}")
            };
            dir.join(name)
        })
        .find(|path| !path.exists())
        .ok_or_else(|| ImportRefusal::Io("no free file name".into()))?;

    let partial = destination.with_extension(format!("{extension}.partial"));
    std::fs::copy(source, &partial).map_err(|e| {
        let _ = std::fs::remove_file(&partial); // ignore-ok: best-effort cleanup of the half-copy; the copy error is what gets reported
        ImportRefusal::Io(format!("copy failed: {e}"))
    })?;
    std::fs::rename(&partial, &destination).map_err(|e| {
        let _ = std::fs::remove_file(&partial); // ignore-ok: best-effort cleanup; the rename error is what gets reported
        ImportRefusal::Io(format!("could not move the copy into place: {e}"))
    })?;
    crate::mod_repair::note_import();
    Ok(destination)
}

fn mod_stem(raw: &str) -> String {
    let mut units = 0;
    let kept: String = raw
        .chars()
        .map(|c| if keeps_in_file_name(c) { c } else { '_' })
        .take_while(|c| {
            units += c.len_utf16();
            units <= IMPORT_NAME_MAX
        })
        .collect();
    let stem = kept.trim_matches(|c: char| c == ' ' || c == '.');
    if stem.is_empty() {
        "mod".to_owned()
    } else if is_device_name(stem) {
        format!("_{stem}")
    } else {
        stem.to_owned()
    }
}

fn keeps_in_file_name(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || " _-().".contains(c)
    } else {
        !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }
}

fn is_device_name(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or_default().trim_end();
    let base = base.to_ascii_uppercase();
    let port = base
        .strip_prefix("COM")
        .or_else(|| base.strip_prefix("LPT"));
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || port.is_some_and(|number| {
            let mut digits = number.chars();
            matches!(
                (digits.next(), digits.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
}
