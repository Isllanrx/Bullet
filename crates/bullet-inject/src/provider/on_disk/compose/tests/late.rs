use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::super::super::plan::{current_key, plan_in_time};
use super::super::late::{self, Job, LATE_MOD};
use super::*;
use crate::error::InjectError;

const TEXT: u64 = 0x5EED_0000_0000_0099;
const SHORT: Duration = Duration::from_millis(60);

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn with_a_name(test: &str) -> (Fixture, MutexGuard<'static, ()>) {
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let fixture = setup(test);
    let text = fixture.game().join("DATA/FINAL/Text.en_US.wad.client");
    game_archive(&text, &[TEXT]);
    add_mod(&fixture, LATE_MOD, "Text.en_US.wad.client", TEXT);
    (fixture, turn)
}

fn arm(fixture: &Fixture, patience: Duration) -> Result<Planned, InjectError> {
    let store = fixture.0.join("plans");
    let names = ["skin".to_owned(), LATE_MOD.to_owned()];
    let (game, mods) = (fixture.game(), fixture.mods());
    let cancel = AtomicBool::new(false);
    plan_in_time(Some(&store), &game, &mods, &names, patience, &cancel)
}

fn slow_name(fixture: &Fixture) -> (std::sync::mpsc::Sender<late::Outcome>, Arc<AtomicBool>) {
    let (game, mods) = (fixture.game(), fixture.mods());
    let never = AtomicBool::new(false);
    let key = current_key(&game, &mods, &[LATE_MOD.to_owned()], &never).expect("key");
    let (send, done) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = Arc::clone(&stop);
    late::leave_running(Job { key, stop, done });
    (send, stopped)
}

#[test]
fn a_name_that_is_not_ready_never_holds_the_skin_back() {
    let (fixture, _turn) = with_a_name("late_name");
    let (_never_sent, stopped) = slow_name(&fixture);
    let planned = arm(&fixture, SHORT).expect("the skin alone");
    assert_eq!(planned.patch.slot_count(), 1);
    assert!(
        planned
            .patch
            .wads
            .keys()
            .all(|wad| wad.ends_with("Zed.wad.client"))
    );
    planned.origin.keep_now(Some(&fixture.0.join("plans")));
    assert!(!stopped.load(Ordering::Relaxed));
    late::stop();
    assert!(
        stopped.load(Ordering::Relaxed),
        "nothing goes on after the arm"
    );

    let next = arm(&fixture, Duration::MAX).expect("both");
    assert_eq!(next.patch.slot_count(), 2, "the name is not lost for good");
}

#[test]
fn a_name_that_is_ready_enters_with_the_skin() {
    let (fixture, _turn) = with_a_name("ready_name");
    let planned = arm(&fixture, Duration::from_secs(30)).expect("both");
    assert_eq!(planned.patch.slot_count(), 2);
    planned.origin.keep_now(Some(&fixture.0.join("plans")));
    let again = arm(&fixture, Duration::ZERO).expect("kept");
    assert!(again.origin.is_kept());
    assert_eq!(again.patch.slot_count(), 2);
}

#[test]
fn a_warm_up_cut_short_leaves_the_name_to_the_arm() {
    let (fixture, _turn) = with_a_name("handed_name");
    let (send, stopped) = slow_name(&fixture);
    let key = {
        let never = AtomicBool::new(false);
        let (game, mods) = (fixture.game(), fixture.mods());
        current_key(&game, &mods, &[LATE_MOD.to_owned()], &never).expect("key")
    };
    let (game, mods) = (fixture.game(), fixture.mods());
    let job = late::start(&game, &mods, &[LATE_MOD.to_owned()], key).expect("the running one");
    let cut = job.wait(Duration::MAX, &AtomicBool::new(true));
    assert!(matches!(cut, Some(Err(InjectError::Cancelled))));
    assert!(!stopped.load(Ordering::Relaxed));

    drop(send);
    let planned = arm(&fixture, Duration::MAX).expect("the skin");
    assert_eq!(
        planned.patch.slot_count(),
        1,
        "a name that failed costs only the name"
    );
}
