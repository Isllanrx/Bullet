use super::*;
use crate::provider::{ProviderPolicy, ProviderSelector, selector};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bullet_provider_ltk_{name}_{}_{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: clear previous test fixture
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn selector_falls_back_to_ltk_standalone_when_ltf_unlinked_or_missing_manager() {
    let dir = temp_dir("fallback_standalone");
    std::fs::write(dir.join(STANDALONE_HOST_EXE), b"host").expect("host");
    std::fs::write(dir.join(STANDALONE_DLL_FILE), b"clean standalone dll").expect("dll");

    let ctx = ProviderSelectionContext {
        tools_dirs: vec![dir.clone()],
        game_dir: dir.clone(),
        policy: ProviderPolicy::Auto,
        check_system_standalone: false,
        ltf_linked: false,
        manager_state: Some(ManagerInstallState::Missing),
    };
    let sel = ProviderSelector::resolve(&ctx);
    let chosen = sel.chosen.expect("standalone fallback chosen");
    assert_eq!(chosen.kind, ProviderKind::LtkStandalone);
    assert!(chosen.capabilities.builds_own_overlay);

    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup test fixture
}

#[test]
fn selector_rejects_host_locked_standalone_dll() {
    let dir = temp_dir("locked_standalone");
    std::fs::write(dir.join(STANDALONE_HOST_EXE), b"host").expect("host");
    std::fs::write(
        dir.join(STANDALONE_DLL_FILE),
        b"ERROR host verification failed [VRF00000008]",
    )
    .expect("locked dll");

    let ctx = ProviderSelectionContext {
        tools_dirs: vec![dir.clone()],
        game_dir: dir.clone(),
        policy: ProviderPolicy::Force(ProviderKind::LtkStandalone),
        check_system_standalone: false,
        ltf_linked: false,
        manager_state: Some(ManagerInstallState::Missing),
    };
    let sel = ProviderSelector::resolve(&ctx);
    assert!(sel.chosen.is_none());
    assert!(sel.summary().contains("VRF00000008"));

    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup test fixture
}

#[test]
fn selector_prefers_ltf_when_linked_and_manager_ready() {
    let dir = temp_dir("prefer_ltf");
    std::fs::write(dir.join(LTF_LAUNCHER_EXE), b"launcher").expect("launcher");
    std::fs::write(dir.join(LTF_BRIDGE_DLL), b"bridge").expect("bridge");
    std::fs::write(dir.join(STANDALONE_HOST_EXE), b"host").expect("host");
    std::fs::write(dir.join(STANDALONE_DLL_FILE), b"dll").expect("dll");

    let ctx = ProviderSelectionContext {
        tools_dirs: vec![dir.clone()],
        game_dir: dir.clone(),
        policy: ProviderPolicy::Auto,
        check_system_standalone: false,
        ltf_linked: true,
        manager_state: Some(ManagerInstallState::Ready {
            path: dir.join("ltk-manager.exe"),
            version: Some((1, 33, 0)),
        }),
    };
    let sel = ProviderSelector::resolve(&ctx);
    let chosen = sel.chosen.expect("ltf chosen");
    assert_eq!(chosen.kind, ProviderKind::Ltf);
    assert!(!chosen.capabilities.builds_own_overlay);

    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup test fixture
}

#[test]
fn standalone_pair_is_found_in_a_single_folder() {
    let dir = temp_dir("pair_in");
    assert!(standalone_pair_in(&dir).is_none());
    std::fs::write(dir.join(STANDALONE_HOST_EXE), b"host").expect("host");
    std::fs::write(dir.join(STANDALONE_DLL_FILE), b"dll").expect("dll");
    assert!(standalone_pair_in(&dir).is_some());
    assert!(selector::dir_has_any_valid_pair(&dir));

    let _ = std::fs::remove_dir_all(&dir); // ignore-ok: cleanup test fixture
}

#[test]
fn ltk_policies_are_parsed() {
    assert_eq!(
        selector::parse_policy("ltk-standalone"),
        ProviderPolicy::Force(ProviderKind::LtkStandalone)
    );
    assert_eq!(
        selector::parse_policy("ltf"),
        ProviderPolicy::Force(ProviderKind::Ltf)
    );
}
