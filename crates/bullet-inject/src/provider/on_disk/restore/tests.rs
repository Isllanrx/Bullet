use super::*;

fn claim_for(handoff: &Arc<StdMutex<Handoff>>) -> PlacementClaim {
    PlacementClaim {
        handoff: Arc::clone(handoff),
        game_dir: PathBuf::from("/nonexistent/game"),
        patch: Arc::new(wadalign::WadAlignPatch::default()),
    }
}

#[test]
fn a_build_dropped_before_placement_places_nothing() {
    let handoff = Arc::new(StdMutex::new(Handoff::Running));
    drop(claim_for(&handoff));

    assert_eq!(*lock(&handoff), Handoff::Abandoned);
    let placed = place(
        Path::new("/nonexistent/game"),
        &wadalign::WadAlignPatch::default(),
        &handoff,
    );
    assert!(matches!(placed, Placement::Abandoned));
}

#[test]
fn a_claimed_placement_is_left_to_its_session() {
    let handoff = Arc::new(StdMutex::new(Handoff::Running));
    let claim = claim_for(&handoff);
    claim.claim();
    drop(claim);

    assert_eq!(*lock(&handoff), Handoff::Claimed);
}

#[tokio::test]
async fn a_new_arm_waits_for_a_placement_still_in_flight() {
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _serial = lock(&PLACEMENT);
        held_tx.send(()).expect("held");
        release_rx.recv().expect("release");
    });
    held_rx.recv().expect("lock taken");

    let waiting =
        tokio::time::timeout(std::time::Duration::from_millis(100), wait_for_placement()).await;
    assert!(
        waiting.is_err(),
        "the wait returned while a placement held the lock"
    );

    release_tx.send(()).expect("release sent");
    tokio::time::timeout(std::time::Duration::from_secs(5), wait_for_placement())
        .await
        .expect("the wait ends once the placement is done");
    holder.join().expect("holder thread");
}

#[test]
fn only_a_plan_that_does_not_fit_the_game_files_is_blamed_for_a_failed_write() {
    use std::io::ErrorKind;
    let blamed = |kind: ErrorKind| {
        crate::provider::on_disk::plan::does_not_fit(&InjectError::Io(kind.into()))
    };
    assert!(blamed(ErrorKind::InvalidInput) && blamed(ErrorKind::UnexpectedEof));
    for kind in [
        ErrorKind::PermissionDenied,
        ErrorKind::StorageFull,
        ErrorKind::Other,
    ] {
        assert!(!blamed(kind), "{kind:?}");
    }
}
