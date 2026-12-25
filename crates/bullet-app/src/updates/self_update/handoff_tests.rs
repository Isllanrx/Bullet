use super::handoff::*;
use super::*;

fn exit(code: u32) -> std::process::ExitStatus {
    #[cfg(windows)]
    {
        std::os::windows::process::ExitStatusExt::from_raw(code)
    }
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::from_raw(i32::try_from(code).unwrap_or(1) << 8)
    }
}

fn setup_script() -> String {
    include_str!("../../../../../installer/bullet.iss").replace("\r\n", "\n")
}

#[test]
fn test_the_start_line_the_setup_writes_is_the_one_bullet_waits_for() {
    let format = setup_script()
        .lines()
        .find_map(|line| {
            let start = line.find("'Bullet: setup %s starting")?;
            let rest = &line[start + 1..];
            rest.find('\'').map(|end| rest[..end].to_owned())
        })
        .expect("the setup logs its start");
    let written = format.replacen("%s", "1.23.0", 1).replace("%s", "x");
    assert!(setup_started(&format!(
        "2026-12-15 10:00:00.000   {written}"
    )));
    assert!(!setup_started(
        "Setup version: Inno Setup 6.4.0\nBullet: relaunch after install=yes"
    ));
}

#[test]
fn test_the_setup_reopens_bullet_itself_when_an_update_does_not_install() {
    let script = setup_script();
    let deinit = script
        .split("procedure DeinitializeSetup;")
        .nth(1)
        .expect("DeinitializeSetup");
    assert!(
        deinit
            .trim_start()
            .starts_with("begin\n  RelaunchAfterFailedUpdate;")
    );
    let relaunch = script
        .split("procedure RelaunchAfterFailedUpdate;")
        .nth(1)
        .and_then(|body| body.split("\nend;").next())
        .expect("RelaunchAfterFailedUpdate");
    for needed in [
        "not SetupInitialized or InstallSucceeded or not WizardSilent",
        "{param:relaunch|0}",
        "else if Exec(AppExe",
    ] {
        assert!(relaunch.contains(needed), "{needed}");
    }
    let post_install = script
        .split("if CurStep = ssPostInstall then")
        .nth(1)
        .expect("ssPostInstall");
    assert!(
        post_install
            .trim_start()
            .starts_with("begin\n    InstallSucceeded := True;")
    );
}

#[test]
fn test_the_setup_starts_bullet_with_its_own_rights() {
    let script = include_str!("../../../../../installer/bullet.iss").to_ascii_lowercase();
    assert!(script.contains("privilegesrequired=admin"));
    for lowered in ["runasoriginaluser", "execasoriginaluser"] {
        assert!(
            !script.contains(lowered),
            "{lowered} starts Bullet without the rights its manifest asks for (error 740)"
        );
    }
    let offered: Vec<&str> = script
        .lines()
        .filter(|line| line.contains(" postinstall"))
        .collect();
    assert!(!offered.is_empty());
    for line in offered {
        assert!(
            line.contains("runascurrentuser"),
            "a postinstall step drops the rights of the setup by default: {line}"
        );
    }
}

fn clock(limit_secs: u64) -> WaitClock<impl FnMut() -> std::time::Duration> {
    let mut now = std::time::Duration::ZERO;
    WaitClock {
        poll: std::time::Duration::ZERO,
        limit: std::time::Duration::from_secs(limit_secs),
        elapsed: move || {
            now += std::time::Duration::from_secs(1);
            now
        },
    }
}

#[test]
fn test_bullet_stops_waiting_once_the_setup_has_started() {
    let mut polls = 0;
    let wait = wait_for_setup(
        || Ok(None),
        || {
            polls += 1;
            polls == 3
        },
        clock(600),
    );
    assert!(matches!(wait, SetupWait::TookOver));
    assert_eq!(polls, 3);
    let wait = wait_for_setup(|| Ok(Some(exit(5))), || true, clock(600));
    assert!(matches!(wait, SetupWait::Exited(Ok(status)) if status.code() == Some(5)));
}

#[test]
fn test_bullet_gives_up_on_a_setup_that_never_moves_and_does_not_reopen() {
    let mut polls = 0u64;
    let wait = wait_for_setup(
        || {
            polls += 1;
            Ok(None)
        },
        || false,
        clock(600),
    );
    assert!(matches!(wait, SetupWait::TimedOut));
    assert_eq!(polls, 600, "one poll per simulated second until the limit");
    assert!(!parent_relaunches(&wait, Some(false)));
    assert!(!parent_relaunches(&wait, None));
}

#[test]
fn test_bullet_reopens_itself_only_when_the_setup_never_started() {
    assert!(!parent_relaunches(&SetupWait::TookOver, Some(true)));
    assert!(!parent_relaunches(
        &SetupWait::Exited(Ok(exit(0))),
        Some(false)
    ));
    assert!(parent_relaunches(
        &SetupWait::Exited(Ok(exit(1))),
        Some(false)
    ));
    assert!(!parent_relaunches(
        &SetupWait::Exited(Ok(exit(4))),
        Some(true)
    ));
    let spawn_failed = SetupWait::Exited(Err(std::io::Error::other("denied")));
    assert!(parent_relaunches(&spawn_failed, Some(false)));
    assert!(parent_relaunches(&spawn_failed, None));
}

#[test]
fn test_without_a_setup_log_the_exit_code_decides_who_reopens_bullet() {
    for ran in 2..=8 {
        assert!(
            !parent_relaunches(&SetupWait::Exited(Ok(exit(ran))), None),
            "exit {ran} comes from an initialised setup, which reopens Bullet itself"
        );
    }
    for never_ran in [1, 1223] {
        assert!(
            parent_relaunches(&SetupWait::Exited(Ok(exit(never_ran))), None),
            "exit {never_ran} means the setup never initialised"
        );
    }
    assert!(!parent_relaunches(&SetupWait::Exited(Ok(exit(0))), None));
}

#[test]
fn test_the_next_start_reads_whether_the_failed_setup_ran() {
    let dir = std::env::temp_dir().join(format!("bullet_setup_ran_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let ran = dir.join("setup-1.23.0.log");
    std::fs::write(
        &ran,
        "\u{feff}x Bullet: setup 1.23.0 starting; previous version=1.22.0",
    )
    .expect("log");
    let empty = dir.join("setup-1.24.0.log");
    std::fs::write(&empty, b"").expect("log");
    assert_eq!(log_shows_setup_start(&ran), Some(true));
    assert_eq!(log_shows_setup_start(&empty), Some(false));
    assert_eq!(log_shows_setup_start(&dir.join("missing.log")), None);
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: fixture cleanup
}

#[test]
fn test_an_accepted_update_announces_its_wait_once_and_only_when_busy() {
    assert!(must_announce_wait(GamePhase::Lobby, false));
    assert!(must_announce_wait(GamePhase::InProgress, false));
    assert!(!must_announce_wait(GamePhase::InProgress, true));
    assert!(!must_announce_wait(GamePhase::None, false));
    assert!(!must_announce_wait(GamePhase::EndOfGame, false));
}
