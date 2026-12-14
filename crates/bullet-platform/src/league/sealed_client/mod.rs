use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedClient {
    Open,
    Sealed { tencent: bool },
}

impl SealedClient {
    #[must_use]
    pub fn needs_elevation(self) -> bool {
        matches!(self, Self::Sealed { .. })
    }

    #[must_use]
    pub fn is_tencent(self) -> bool {
        matches!(self, Self::Sealed { tencent: true })
    }
}

#[must_use]
pub fn looks_tencent(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let lower = text.to_ascii_lowercase();
    lower.contains("wegame")
        || lower.contains("tencent")
        || lower.contains("rail_apps")
        || lower.contains("\\tcls")
        || lower.contains("/tcls")
        || text.contains("英雄联盟")
        || path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("LeagueClient"))
}

#[must_use]
pub fn is_tencent_game_dir(game_dir: &Path) -> bool {
    looks_tencent(game_dir)
        || game_dir
            .join("DATA")
            .join("FINAL")
            .join("Localized")
            .join("Global.zh_CN.wad.client")
            .is_file()
        || game_dir.parent().is_some_and(|root| {
            root.join("LeagueClient")
                .join("LeagueClientUx.exe")
                .is_file()
        })
}

#[must_use]
pub fn classify(
    lockfile: &Path,
    client_elevated: Option<bool>,
    lockfile_usable: bool,
) -> SealedClient {
    if lockfile_usable || client_elevated != Some(true) {
        return SealedClient::Open;
    }
    SealedClient::Sealed {
        tencent: looks_tencent(lockfile),
    }
}

#[must_use]
pub fn client_is_sealed(lockfile: &Path, client_pid: Option<u32>) -> SealedClient {
    let Some(pid) = client_pid else {
        return SealedClient::Open;
    };
    let usable = std::fs::read(lockfile).is_ok_and(|b| !b.is_empty());
    classify(lockfile, crate::elevation::is_process_elevated(pid), usable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tencent() -> PathBuf {
        PathBuf::from(r"D:\WeGameApps\LeagueClient\lockfile")
    }

    #[test]
    fn only_an_elevated_client_with_an_unusable_lockfile_is_sealed() {
        assert_eq!(
            classify(&tencent(), Some(true), false),
            SealedClient::Sealed { tencent: true }
        );
        let riot = PathBuf::from(r"C:\Riot Games\League of Legends\lockfile");
        assert_eq!(
            classify(&riot, Some(true), false),
            SealedClient::Sealed { tencent: false }
        );
    }

    #[test]
    fn an_empty_lockfile_the_client_is_still_writing_is_never_sealed() {
        assert_eq!(classify(&tencent(), Some(false), false), SealedClient::Open);
        assert_eq!(classify(&tencent(), None, false), SealedClient::Open);
    }

    #[test]
    fn an_elevated_client_whose_lockfile_reads_fine_is_left_alone() {
        assert_eq!(classify(&tencent(), Some(true), true), SealedClient::Open);
    }

    #[test]
    fn a_client_that_is_not_running_is_never_sealed() {
        assert_eq!(client_is_sealed(&tencent(), None), SealedClient::Open);
    }

    #[test]
    fn the_tencent_install_is_recognised_by_path_alone() {
        assert!(looks_tencent(Path::new(r"D:\WeGameApps\LeagueClient")));
        assert!(looks_tencent(Path::new(r"C:\Tencent\LOL")));
        assert!(looks_tencent(Path::new(r"D:\rail_apps\LOL\Game")));
        assert!(looks_tencent(Path::new(r"E:\Game\TCLS\Client.exe")));
        assert!(looks_tencent(Path::new(r"D:\Games\英雄联盟\Game")));
        assert!(looks_tencent(Path::new(
            r"D:\CustomDir\LeagueClient\lockfile"
        )));
        assert!(!looks_tencent(Path::new(
            r"C:\Riot Games\League of Legends"
        )));
    }

    #[test]
    fn tencent_game_dir_recognises_zh_cn_wad_and_league_client_sibling() {
        let root = std::env::temp_dir().join(format!("bullet-cn-detect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test cleanup
        let game = root.join("Game");
        assert!(!is_tencent_game_dir(&game));

        let loc = game.join("DATA").join("FINAL").join("Localized");
        std::fs::create_dir_all(&loc).unwrap();
        std::fs::write(loc.join("Global.zh_CN.wad.client"), b"RW").unwrap();
        assert!(is_tencent_game_dir(&game));

        let _ = std::fs::remove_dir_all(&loc); // ignore-ok: test cleanup
        let lc = root.join("LeagueClient");
        std::fs::create_dir_all(&lc).unwrap();
        std::fs::write(lc.join("LeagueClientUx.exe"), b"MZ").unwrap();
        assert!(is_tencent_game_dir(&game));

        let _ = std::fs::remove_dir_all(&root); // ignore-ok: test cleanup
    }
}
