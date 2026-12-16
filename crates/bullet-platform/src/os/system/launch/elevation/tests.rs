use super::*;

#[test]
fn test_is_elevated_and_process_elevation_query() {
    let own = is_elevated();
    assert_eq!(is_process_elevated(std::process::id()), Some(own));
    assert_eq!(is_process_elevated(0), None);
}

#[test]
fn test_strip_runas_tokens_preserves_other_layers() {
    assert_eq!(strip_runas_tokens("~ RUNASADMIN"), Some(String::new()));
    assert_eq!(
        strip_runas_tokens("~ RUNASADMIN WIN8RTM"),
        Some("~ WIN8RTM".into())
    );
    assert_eq!(strip_runas_tokens("~ WIN8RTM"), None);
    assert!(is_riot_or_league_exe_key(
        r"D:\Riot Games\Riot Client\RiotClientServices.exe"
    ));
    assert!(!is_riot_or_league_exe_key(
        r"C:\Program Files\Rose\Rose.exe"
    ));
}
