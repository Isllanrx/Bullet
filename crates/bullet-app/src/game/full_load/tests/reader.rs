use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::full_load::plan::PlanEntry;
use crate::full_load::policy::{Outcome, Reason, Stop};
use crate::full_load::reader::{Halt, Limits, ReadReport, Shared, Source, read_all};
use crate::full_load::session::outcome_of;

const CHUNK: usize = 300;

struct FakeFile {
    data: Vec<u8>,
    at: usize,
    reads: usize,
    halt_after: Option<(Arc<Shared>, Halt, usize)>,
}

impl Read for FakeFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some((shared, why, after)) = &self.halt_after
            && self.reads == *after
        {
            shared.halt(*why);
        }
        self.reads += 1;
        let n = buf.len().min(self.data.len() - self.at);
        buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

struct FakeSource {
    files: HashMap<PathBuf, Vec<u8>>,
    halt_after: Option<(Arc<Shared>, Halt, usize)>,
}

impl Source for FakeSource {
    fn open(&self, path: &Path) -> std::io::Result<Box<dyn Read>> {
        let data = self
            .files
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        Ok(Box::new(FakeFile {
            data,
            at: 0,
            reads: 0,
            halt_after: self.halt_after.clone(),
        }))
    }
}

fn game() -> PathBuf {
    PathBuf::from("game")
}

fn whole(rel: &str, size: usize) -> PlanEntry {
    PlanEntry {
        rel: rel.to_owned(),
        size: size as u64,
        toc_only: false,
    }
}

fn source(files: &[(&str, Vec<u8>)], halt_after: Option<(Arc<Shared>, Halt, usize)>) -> FakeSource {
    FakeSource {
        files: files
            .iter()
            .map(|(rel, data)| (game().join(rel), data.clone()))
            .collect(),
        halt_after,
    }
}

fn limits(reserve: u64) -> Limits {
    Limits {
        budget: u64::MAX,
        reserve,
        chunk: CHUNK,
    }
}

fn run(
    entries: &[PlanEntry],
    source: &FakeSource,
    shared: &Shared,
    avail: u64,
    reserve: u64,
) -> ReadReport {
    let mut avail = || Some(avail);
    read_all(
        entries,
        &game(),
        source,
        shared,
        limits(reserve),
        &mut avail,
    )
}

#[test]
fn every_file_is_read_to_the_end_and_counted() {
    let shared = Shared::default();
    let source = source(&[("a", vec![1; 20]), ("b", vec![2; 5])], None);
    let entries = [whole("a", 20), whole("b", 5)];
    let report = run(&entries, &source, &shared, 1 << 40, 0);
    assert_eq!(report.files, 2);
    assert_eq!(report.bytes, 25);
    assert_eq!(shared.bytes(), 25);
    assert_eq!(
        report.covered,
        [(game().join("a"), 20), (game().join("b"), 5)]
    );
    assert_eq!(
        outcome_of(&report, entries.len()),
        (Outcome::Done, Reason::None)
    );
}

#[test]
fn a_missing_file_is_counted_and_the_next_one_is_still_read() {
    let shared = Shared::default();
    let source = source(&[("b", vec![2; 5])], None);
    let entries = [whole("gone", 9), whole("b", 5)];
    let report = run(&entries, &source, &shared, 1 << 40, 0);
    assert_eq!((report.files, report.failed_files, report.bytes), (1, 1, 5));
    assert!(
        report
            .first_error
            .as_deref()
            .is_some_and(|e| e.starts_with("gone"))
    );
    assert_eq!(
        outcome_of(&report, entries.len()),
        (Outcome::Done, Reason::None)
    );
}

#[test]
fn skip_league_and_shutdown_each_stop_within_one_chunk() {
    for (why, outcome, reason) in [
        (Halt::User, Outcome::Skipped, Reason::User),
        (Halt::LeagueOpened, Outcome::Aborted, Reason::LeagueOpened),
        (Halt::Shutdown, Outcome::Aborted, Reason::Shutdown),
    ] {
        let shared = Arc::new(Shared::default());
        let source = source(
            &[("a", vec![1; 1000]), ("b", vec![2; 1000])],
            Some((Arc::clone(&shared), why, 2)),
        );
        let entries = [whole("a", 1000), whole("b", 1000)];
        let report = run(&entries, &source, &shared, 1 << 40, 0);
        assert_eq!(report.halted, Some(why));
        assert_eq!(
            report.bytes,
            3 * CHUNK as u64,
            "{why:?} stops right after the chunk in flight"
        );
        assert!(report.covered.is_empty());
        assert_eq!(outcome_of(&report, entries.len()), (outcome, reason));
    }
}

#[test]
fn a_halt_before_reading_reads_nothing() {
    let shared = Shared::default();
    shared.halt(Halt::Shutdown);
    shared.halt(Halt::User);
    let source = source(&[("a", vec![1; 10])], None);
    let report = run(&[whole("a", 10)], &source, &shared, 1 << 40, 0);
    assert_eq!((report.files, report.bytes), (0, 0));
    assert_eq!(report.halted, Some(Halt::Shutdown), "the first reason wins");
}

#[test]
fn available_memory_below_the_reserve_stops_after_the_file() {
    let shared = Shared::default();
    let source = source(&[("a", vec![1; 10]), ("b", vec![2; 10])], None);
    let entries = [whole("a", 10), whole("b", 10)];
    let report = run(&entries, &source, &shared, 100, 200);
    assert_eq!(report.stop, Some(Stop::Memory));
    assert_eq!((report.files, report.bytes), (1, 10));
    assert_eq!(
        outcome_of(&report, entries.len()),
        (Outcome::Partial, Reason::Memory)
    );
}

#[test]
fn a_toc_entry_reads_only_the_header_and_its_table() {
    let mut wad = vec![0u8; 272 + 2 * 32 + 500];
    wad[..4].copy_from_slice(&[b'R', b'W', 3, 4]);
    wad[268..272].copy_from_slice(&2u32.to_le_bytes());
    let size = wad.len();
    let shared = Shared::default();
    let source = source(
        &[("m.wad.client", wad), ("bad.wad.client", vec![0; 300])],
        None,
    );
    let entries = [
        PlanEntry {
            rel: "m.wad.client".into(),
            size: size as u64,
            toc_only: true,
        },
        PlanEntry {
            rel: "bad.wad.client".into(),
            size: 300,
            toc_only: true,
        },
    ];
    let report = run(&entries, &source, &shared, 1 << 40, 0);
    assert_eq!(report.files, 1);
    assert_eq!(
        report.failed_files, 1,
        "a file that is not a WAD is a typed failure"
    );
    assert_eq!(report.bytes, 272 + 64 + 272);
    assert!(
        report.covered.is_empty(),
        "a TOC read does not cover the whole file"
    );
}

#[test]
fn reaching_the_budget_with_files_left_still_ends_as_done() {
    let report = ReadReport {
        files: 1,
        stop: Some(Stop::Budget),
        ..ReadReport::default()
    };
    assert_eq!(outcome_of(&report, 3), (Outcome::Done, Reason::Budget));
}
