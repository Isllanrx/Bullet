use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{UNINSTALL_FLAG, UninstallCleanup, clean};

struct Drive(PathBuf);

impl Drive {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("bullet_uninstall_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: stale fixture of an earlier run
        std::fs::create_dir_all(&root).expect("fixture root");
        Self(root)
    }

    fn copies(&self) -> PathBuf {
        self.0.join("_bullet_sources")
    }

    fn file(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("fixture folder");
        std::fs::write(&path, content).expect("fixture file");
        path
    }

    fn prepared(&self) -> PathBuf {
        self.file("_bullet_sources/index.json", INDEX);
        self.file("_bullet_sources/DATA/FINAL/copy.wad.client", "copy");
        self.copies()
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // ignore-ok: fixture cleanup
    }
}

const INDEX: &str = r#"{"version":2,"entries":{}}"#;

fn run(folder: &Path) -> UninstallCleanup {
    clean(false, || true, || BTreeSet::from([folder.to_path_buf()]))
}

fn kept(folder: PathBuf) -> UninstallCleanup {
    UninstallCleanup::CopiesKept(vec![folder])
}

#[test]
fn test_an_open_game_keeps_everything_and_restores_nothing() {
    let drive = Drive::new("open");
    let copies = drive.prepared();
    let outcome = clean(true, || unreachable!(), || unreachable!());
    assert_eq!(outcome, UninstallCleanup::GameOpen);
    assert!(copies.join("index.json").is_file());
}

#[test]
fn test_a_failed_restore_keeps_the_copies() {
    let drive = Drive::new("failed");
    let copies = drive.prepared();
    let outcome = clean(false, || false, || unreachable!());
    assert_eq!(outcome, UninstallCleanup::NotRestored);
    assert!(copies.join("DATA/FINAL/copy.wad.client").is_file());
}

#[test]
fn test_restored_originals_let_the_marked_folder_go() {
    let drive = Drive::new("clean");
    let copies = drive.prepared();
    assert_eq!(run(&copies), UninstallCleanup::Clean);
    assert!(!copies.exists());
    assert!(drive.0.is_dir());
    assert_eq!(run(&copies), UninstallCleanup::Clean);
}

#[test]
fn test_a_folder_without_the_marker_is_not_deleted() {
    let drive = Drive::new("unmarked");
    let theirs = drive.file("_bullet_sources/holiday.jpg", "photo");
    assert_eq!(run(&drive.copies()), kept(drive.copies()));
    assert!(theirs.is_file());
}

#[test]
fn test_a_marked_folder_under_another_name_is_not_deleted() {
    let drive = Drive::new("renamed");
    let index = drive.file("Photos/index.json", INDEX);
    let folder = drive.0.join("Photos");
    assert_eq!(run(&folder), kept(folder.clone()));
    assert!(index.is_file());
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .status()
        .expect("mklink");
    assert!(status.success());
}

#[cfg(windows)]
#[test]
fn test_a_junction_in_place_of_the_folder_is_never_followed() {
    let drive = Drive::new("linked_root");
    let index = drive.file("elsewhere/index.json", INDEX);
    junction(&drive.copies(), &drive.0.join("elsewhere"));
    assert_eq!(run(&drive.copies()), kept(drive.copies()));
    assert!(index.is_file());
}

#[cfg(windows)]
#[test]
fn test_a_junction_inside_the_folder_leaves_its_target() {
    let drive = Drive::new("linked_child");
    let copies = drive.prepared();
    let original = drive.file("Riot Games/game.wad.client", "original");
    junction(&copies.join("linked"), &drive.0.join("Riot Games"));
    assert_eq!(run(&copies), UninstallCleanup::Clean);
    assert!(!copies.exists());
    assert!(original.is_file());
}

fn script(source: &str) -> String {
    source.replace("\r\n", "\n")
}

fn setup() -> String {
    script(include_str!("../../../../../../../installer/bullet.iss"))
}

fn removal() -> String {
    script(include_str!("../../../../../../../installer/uninstall.iss"))
}

fn section<'a>(text: &'a str, name: &str) -> &'a str {
    text.split(&format!("\n[{name}]\n"))
        .nth(1)
        .and_then(|body| body.split("\n[").next())
        .expect(name)
}

fn procedure<'a>(text: &'a str, name: &str) -> &'a str {
    text.split(&format!("\nprocedure {name}"))
        .nth(1)
        .and_then(|body| body.split("\nend;").next())
        .expect(name)
}

#[test]
fn test_the_uninstaller_asks_bullet_before_it_deletes_the_record() {
    let removal = removal();
    let asked = procedure(&removal, "PutGameFilesBack;");
    assert!(asked.contains(&format!("Exec(App, '{UNINSTALL_FLAG}'")));
    for outcome in [UninstallCleanup::Clean, kept(PathBuf::new())] {
        let code = format!("ResultCode = {}", outcome.exit_code());
        assert!(asked.contains(&code), "{code}");
    }
    for outcome in [UninstallCleanup::GameOpen, UninstallCleanup::NotRestored] {
        let code = format!("ResultCode = {}", outcome.exit_code());
        assert!(!asked.contains(&code), "{code}");
    }
    let record = procedure(&removal, "RemoveRecord;");
    assert!(record.contains("if not GameFilesBack then"));
    assert!(record.contains("DataDir + '\\state'"));
    let setup = setup();
    assert!(!section(&setup, "UninstallDelete").contains("\\Bullet\\state"));
    let steps = procedure(&setup, "CurUninstallStepChanged(");
    let at = |needle: &str| steps.find(needle).expect("uninstall step");
    assert!(at("PutGameFilesBack;") < at("usPostUninstall"));
    assert!(at("usPostUninstall") < at("RemoveRecord;"));
}

#[test]
fn test_the_uninstaller_takes_the_caches_and_asks_before_the_user_content() {
    let setup = setup();
    let deleted = section(&setup, "UninstallDelete");
    for folder in ["cache", "overlay_base", "overlay_manifest.json"] {
        assert!(deleted.contains(&format!("{{localappdata}}\\Bullet\\{folder}\"")));
    }
    for folder in ["custom_mods", "library", "skins"] {
        assert!(!deleted.contains(folder), "{folder}");
    }
    assert!(setup.contains("MB_YESNO, IDNO) = IDYES"));
}

#[test]
fn test_an_update_over_an_installation_runs_no_removal() {
    let setup = setup();
    let install = procedure(&setup, "CurStepChanged(");
    for removal in ["PutGameFilesBack", "RemoveRecord", "RestoreDeveloperMode"] {
        assert!(!install.contains(removal), "{removal}");
        assert_eq!(setup.matches(&format!("{removal};")).count(), 1);
    }
    assert!(!setup.contains(UNINSTALL_FLAG));
}

#[test]
fn test_developer_mode_is_turned_off_only_when_the_setup_turned_it_on() {
    let (setup, removal) = (setup(), removal());
    assert!(!setup.contains("AllowDevelopmentWithoutDevLicense"));
    let on = procedure(&removal, "TurnDeveloperModeOn;");
    let already = on.find("(Current = 1) then").expect("already on");
    assert!(already < on.find("RegWriteDWordValue").expect("write"));
    let off = procedure(&removal, "RestoreDeveloperMode;");
    let remembered = off.find("(Marker = 1)").expect("marker read");
    assert!(remembered < off.find("DevModeValue, 0)").expect("turned off"));
}

#[test]
fn test_every_setup_language_explains_what_was_kept() {
    let (setup, removal) = (setup(), removal());
    for language in section(&setup, "Languages")
        .lines()
        .filter_map(|line| line.strip_prefix("Name: \"")?.split('"').next())
    {
        for message in ["UninstallFilesKept", "UninstallCopiesKept"] {
            let line = format!("\n{language}.{message}=");
            assert!(removal.contains(&line), "{language}.{message}");
        }
    }
}
