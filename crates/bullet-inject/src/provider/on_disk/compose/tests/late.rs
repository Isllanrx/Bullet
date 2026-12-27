use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::super::super::late::{self, Job, LATE_MOD, plan_in_time};
use super::super::super::plan::current_key;
use super::super::super::warm::plan_gate;
use super::*;
use crate::error::InjectError;

const TEXT: u64 = 0x5EED_0000_0000_0099;
const SHORT: Duration = Duration::from_millis(60);
const LONG: Duration = Duration::from_secs(30);

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn with_a_name(test: &str) -> (Fixture, MutexGuard<'static, ()>) {
    let turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    late::stop();
    let fixture = setup(test);
    let text = fixture.game().join("DATA/FINAL/Text.en_US.wad.client");
    game_archive(&text, &[TEXT]);
    add_mod(&fixture, LATE_MOD, "Text.en_US.wad.client", TEXT);
    add_mod(&fixture, LATE_MOD, "Zed.wad.client", ZED + 1);
    (fixture, turn)
}

fn names() -> [String; 2] {
    ["skin".to_owned(), LATE_MOD.to_owned()]
}

fn arm(fixture: &Fixture, patience: Duration) -> Planned {
    let store = fixture.0.join("plans");
    let (game, mods) = (fixture.game(), fixture.mods());
    let cancel = AtomicBool::new(false);
    plan_in_time(Some(&store), &game, &mods, &names(), patience, &cancel).expect("plan")
}

fn name_still_running(fixture: &Fixture) -> Arc<Job> {
    let never = AtomicBool::new(false);
    let name = [LATE_MOD.to_owned()];
    let key = current_key(&fixture.game(), &fixture.mods(), &name, &never);
    assert!(key.is_some());
    let job = Job::of(key);
    late::run(Arc::clone(&job));
    job
}

#[test]
fn a_slow_name_never_holds_back_a_skin_that_changes_the_same_archive() {
    let (fixture, _turn) = with_a_name("late_name");
    let _running = name_still_running(&fixture);
    let planned = arm(&fixture, SHORT);
    assert_eq!(planned.patch.slot_count(), 1, "the skin alone");
    planned.origin.keep_now(Some(&fixture.0.join("plans")));
    late::stop();

    let next = arm(&fixture, LONG);
    assert_eq!(next.patch.slot_count(), 3, "the name is not lost for good");
}

#[test]
fn a_name_that_is_ready_enters_with_the_skin() {
    let (fixture, _turn) = with_a_name("ready_name");
    let planned = arm(&fixture, LONG);
    assert_eq!(planned.patch.slot_count(), 3);
    planned.origin.keep_now(Some(&fixture.0.join("plans")));
    late::stop();
    let again = arm(&fixture, Duration::ZERO);
    assert!(again.origin.is_kept(), "nothing is prepared again");
    assert_eq!(again.patch.slot_count(), 3);
}

#[test]
fn a_game_about_to_start_never_waits_for_the_name() {
    let now = std::time::Instant::now();
    let second = Duration::from_secs(1);
    let time = |left: u32, planning: u32| {
        late::time_for_the_name(
            3 * second,
            Some(now + left * second),
            now,
            planning * second,
        )
    };
    assert_eq!(
        late::time_for_the_name(3 * second, None, now, second),
        Some(3 * second)
    );
    assert_eq!(time(10, 1), Some(3 * second));
    assert_eq!(time(5, 1), Some(2 * second), "the arm keeps its own time");
    assert_eq!(time(4, 3), None, "a slow plan needs that time again");
    assert_eq!(time(0, 0), None);

    let (fixture, _turn) = with_a_name("no_time_left");
    let _running = name_still_running(&fixture);
    late::expect_game_by(Some(std::time::Instant::now() + second));
    let started = std::time::Instant::now();
    let planned = arm(&fixture, LONG);
    late::expect_game_by(None);
    assert_eq!(planned.patch.slot_count(), 1, "the skin alone");
    assert!(started.elapsed() < LONG);
}

#[test]
fn a_name_without_a_place_costs_only_the_name() {
    let (fixture, _turn) = with_a_name("no_place");
    name_still_running(&fixture).end(false);
    assert_eq!(arm(&fixture, LONG).patch.slot_count(), 1);
}

#[test]
fn a_warm_up_waiting_for_the_name_leaves_the_plans_free_for_an_arm() {
    let (fixture, _turn) = with_a_name("free_gate");
    let _running = name_still_running(&fixture);
    let cancel = AtomicBool::new(false);
    let store = fixture.0.join("plans");
    let (game, mods) = (fixture.game(), fixture.mods());
    std::thread::scope(|scope| {
        let warm = scope.spawn(|| plan_ahead(Some(&store), &game, &mods, &names(), &cancel));
        let skins = [names()[0].clone()];
        let started = std::time::Instant::now();
        while !super::super::is_planned(Some(&store), &game, &mods, &skins, &cancel) {
            assert!(started.elapsed() < LONG, "the skin is planned first");
            std::thread::sleep(Duration::from_millis(5));
        }
        let (free, freed) = channel();
        scope.spawn(move || {
            drop(plan_gate());
            free.send(())
        });
        let gate = freed.recv_timeout(LONG);
        cancel.store(true, Ordering::Relaxed);
        assert!(gate.is_ok(), "an arm can plan while the name is prepared");
        let ended = warm.join().expect("warm-up");
        assert!(matches!(ended, Err(InjectError::Cancelled)));
    });
}
