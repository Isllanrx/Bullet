use super::*;

#[test]
fn test_the_install_path_is_read_from_the_riot_settings_file() {
    let settings = "auto_patching_enabled_by_player: false\n\
                    product_install_full_path: \"D:/Riot Games/League of Legends\"\n\
                    product_install_root: \"D:/Riot Games\"\n";
    assert_eq!(
        install_path_from_settings(settings),
        Some(PathBuf::from("D:/Riot Games/League of Legends"))
    );
    assert_eq!(
        install_path_from_settings("product_install_root: \"D:/x\"\n"),
        None
    );
    assert_eq!(
        install_path_from_settings("product_install_full_path: \"\"\n"),
        None
    );
}

#[test]
fn test_tools_candidates_all_belong_to_bullet_and_end_with_the_data_folder() {
    let data = PathBuf::from(r"X:\Data\Bullet");
    let candidates = tools_dir_candidates(&data);
    assert_eq!(candidates.last(), Some(&data.join("tools")));
    assert!(candidates.iter().all(|c| c.ends_with("tools")));
    if let Ok(install) = install_dir() {
        assert!(candidates.contains(&install.join("tools")));
    }
}

#[test]
fn test_a_wegame_install_with_sibling_folders_and_the_tm_executable_is_found() {
    let temp = std::env::temp_dir().join(format!("bullet_test_wegame_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp); // ignore-ok: fixture may not exist yet
    let client = temp.join("LeagueClient");
    let game = temp.join("Game");
    std::fs::create_dir_all(&client).expect("client dir");
    std::fs::create_dir_all(game.join("DATA")).expect("game DATA");
    std::fs::write(game.join("League of Legends (TM) Client.exe"), b"exe").expect("game exe");

    assert!(is_valid_game_dir(&game));
    assert_eq!(normalize_game_dir(&client), Some(game.clone()));
    assert_eq!(
        crate::game_version::game_exe(&game),
        game.join("League of Legends (TM) Client.exe")
    );

    let _ = std::fs::remove_dir_all(&temp); // ignore-ok: cleanup fixture after test
}

#[test]
fn test_is_valid_game_dir_distinguishes_game_from_client_root() {
    let temp = std::env::temp_dir().join(format!("bullet_test_game_dir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp); // ignore-ok: cleanup fixture before test

    let client_root = temp.join("League of Legends");
    std::fs::create_dir_all(client_root.join("DATA")).expect("create client DATA");
    std::fs::write(client_root.join("LeagueClientUx.exe"), b"mock client").expect("write client");

    let game_dir = client_root.join("Game");
    std::fs::create_dir_all(game_dir.join("DATA")).expect("create game DATA");
    std::fs::write(game_dir.join("League of Legends.exe"), b"mock").expect("write exe");
    assert!(!is_valid_game_dir(&client_root));
    assert!(is_valid_game_dir(&game_dir));
    assert_eq!(normalize_game_dir(&client_root), Some(game_dir.clone()));
    assert_eq!(normalize_game_dir(&game_dir), Some(game_dir));
    let mac_app = temp.join("League of Legends.app");
    let mac_game = mac_app.join("Contents/LoL/Game");
    let mac_exe_dir = mac_game.join("LeagueofLegends.app/Contents/MacOS");
    let mac_client_dir = mac_app
        .join("Contents/LoL/LeagueClient.app/Contents/Helpers/LeagueClientUx.app/Contents/MacOS");
    for d in [
        mac_game.join("DATA"),
        mac_exe_dir.clone(),
        mac_client_dir.clone(),
    ] {
        std::fs::create_dir_all(d).expect("mac dir");
    }
    std::fs::write(mac_exe_dir.join("LeagueofLegends"), b"macho").expect("mac exe");
    assert!(is_valid_game_dir(&mac_game));
    assert_eq!(normalize_game_dir(&mac_app), Some(mac_game.clone()));
    assert_eq!(normalize_game_dir(&mac_exe_dir), Some(mac_game.clone()));
    assert_eq!(normalize_game_dir(&mac_client_dir), Some(mac_game));
    let _ = std::fs::remove_dir_all(&temp); // ignore-ok: cleanup fixture after test
}

#[test]
fn test_the_discovered_install_names_where_it_was_found_and_is_a_real_game_folder() {
    let found = discover_game_dir_with_source();
    assert_eq!(
        found.as_ref().map(|(dir, _)| dir.clone()),
        discover_game_dir()
    );
    let Some((dir, found_by)) = found else {
        return;
    };
    assert!(is_valid_game_dir(&dir), "{}", dir.display());
    let from_process = crate::game_version::GAME_EXES
        .into_iter()
        .chain(crate::game_version::CLIENT_EXES)
        .any(|exe| exe == found_by);
    if !from_process {
        assert_eq!(found_by, "riot_client_installs");
        assert!(
            riot_league_installs()
                .iter()
                .any(|install| normalize_game_dir(install).as_ref() == Some(&dir))
        );
    }
}

fn scratch(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("bullet_paths_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture may not exist yet
    root
}

fn install(root: &std::path::Path, name: &str) -> PathBuf {
    let game = root.join(name).join("Game");
    std::fs::create_dir_all(game.join("DATA")).expect("data");
    std::fs::write(crate::game_version::game_exe(&game), b"x").expect("exe");
    game
}

#[test]
fn the_folder_the_user_chose_beats_the_one_the_riot_client_registered() {
    let root = scratch("choice");
    let riot = install(&root, "riot");
    let wegame = install(&root, "wegame");
    let found = installed_game_dir(
        Some(wegame.clone()),
        vec![riot.clone()],
        None,
        &mut Vec::new(),
    );
    assert_eq!(found, Some((wegame, "user_choice")));
    let found = installed_game_dir(None, vec![riot.clone()], None, &mut Vec::new());
    assert_eq!(found, Some((riot, "riot_client_installs")));
}

#[test]
fn a_cached_folder_is_dropped_when_another_client_is_running_or_was_chosen() {
    let root = scratch("cached");
    let cached = install(&root, "riot");
    let running = install(&root, "wegame");
    let chosen = install(&root, "chosen");
    let pick = |running: Option<&PathBuf>, chosen: Option<&PathBuf>| {
        game_dir_for(running.cloned(), chosen.cloned(), &cached, || None)
    };
    assert_eq!(pick(Some(&running), Some(&chosen)), Some(running.clone()));
    assert_eq!(pick(None, Some(&chosen)), Some(chosen.clone()));
    assert_eq!(pick(None, None), Some(cached.clone()));
    assert_eq!(pick(Some(&cached), None), Some(cached.clone()));
}
