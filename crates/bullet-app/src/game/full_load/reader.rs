use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use bullet_wad::wad::WAD_HEADER_SIZE;

use super::plan::{PlanEntry, toc_prefix_len};
use super::policy::{RECHECK_EVERY_BYTES, Stop, should_stop};

pub const CHUNK_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    User,
    LeagueOpened,
    Shutdown,
}

impl Halt {
    fn code(self) -> u8 {
        match self {
            Self::User => 1,
            Self::LeagueOpened => 2,
            Self::Shutdown => 3,
        }
    }
}

#[derive(Debug, Default)]
pub struct Shared {
    halt: AtomicU8,
    bytes: AtomicU64,
}

impl Shared {
    pub fn halt(&self, why: Halt) {
        if self
            .halt
            .compare_exchange(0, why.code(), Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            tracing::debug!(?why, "Full loading was already stopping");
        }
    }

    #[must_use]
    pub fn halted(&self) -> Option<Halt> {
        match self.halt.load(Ordering::SeqCst) {
            1 => Some(Halt::User),
            2 => Some(Halt::LeagueOpened),
            3 => Some(Halt::Shutdown),
            _ => None,
        }
    }

    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }
}

pub trait Source {
    fn open(&self, path: &Path) -> std::io::Result<Box<dyn Read>>;
}

pub struct DiskSource;

impl Source for DiskSource {
    fn open(&self, path: &Path) -> std::io::Result<Box<dyn Read>> {
        Ok(Box::new(std::fs::File::open(path)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub budget: u64,
    pub reserve: u64,
    pub chunk: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReadReport {
    pub files: usize,
    pub failed_files: usize,
    pub bytes: u64,
    pub halted: Option<Halt>,
    pub stop: Option<Stop>,
    pub first_error: Option<String>,
    pub covered: Vec<(PathBuf, u64)>,
}

struct Pass<'a> {
    shared: &'a Shared,
    limits: Limits,
    avail: &'a mut dyn FnMut() -> Option<u64>,
    buf: Vec<u8>,
    bytes: u64,
    next_check: u64,
    stop: Option<Stop>,
}

enum FileEnd {
    Complete,
    Interrupted,
}

impl Pass<'_> {
    fn interrupted(&self) -> bool {
        self.stop.is_some() || self.shared.halted().is_some()
    }

    fn count(&mut self, n: usize) {
        let n = n as u64;
        self.bytes += n;
        self.shared.bytes.fetch_add(n, Ordering::Relaxed);
        if self.bytes >= self.next_check {
            self.next_check = self.bytes + RECHECK_EVERY_BYTES;
            self.check_memory();
        }
    }

    fn check_memory(&mut self) {
        let avail = (self.avail)();
        if let Some(Stop::Memory) = should_stop(self.bytes, u64::MAX, avail, self.limits.reserve) {
            self.stop = Some(Stop::Memory);
        }
    }

    fn read_to(&mut self, reader: &mut dyn Read, limit: u64) -> std::io::Result<FileEnd> {
        let mut read = 0u64;
        while read < limit {
            if self.interrupted() {
                return Ok(FileEnd::Interrupted);
            }
            let want = usize::try_from(limit - read)
                .unwrap_or(usize::MAX)
                .min(self.buf.len());
            let n = match reader.read(&mut self.buf[..want]) {
                Ok(0) => return Ok(FileEnd::Complete),
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            read += n as u64;
            self.count(n);
        }
        Ok(FileEnd::Complete)
    }

    fn read_entry(&mut self, entry: &PlanEntry, reader: &mut dyn Read) -> std::io::Result<FileEnd> {
        if !entry.toc_only {
            return self.read_to(reader, u64::MAX);
        }
        let mut header = [0u8; WAD_HEADER_SIZE];
        reader.read_exact(&mut header)?;
        self.count(header.len());
        let toc = toc_prefix_len(&header)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let rest = toc.min(entry.size).saturating_sub(WAD_HEADER_SIZE as u64);
        self.read_to(reader, rest)
    }
}

pub fn read_all(
    entries: &[PlanEntry],
    game_dir: &Path,
    source: &dyn Source,
    shared: &Shared,
    limits: Limits,
    avail: &mut dyn FnMut() -> Option<u64>,
) -> ReadReport {
    let mut pass = Pass {
        shared,
        limits,
        avail,
        buf: vec![0u8; limits.chunk.max(WAD_HEADER_SIZE)],
        bytes: 0,
        next_check: RECHECK_EVERY_BYTES,
        stop: None,
    };
    let mut report = ReadReport::default();
    for entry in entries {
        if pass.interrupted() {
            break;
        }
        let path = entry.path(game_dir);
        let outcome = source
            .open(&path)
            .and_then(|mut reader| pass.read_entry(entry, reader.as_mut()));
        match outcome {
            Ok(FileEnd::Complete) => {
                report.files += 1;
                if !entry.toc_only {
                    report.covered.push((path, entry.size));
                }
                pass.check_memory();
                if pass.stop.is_none() && pass.bytes >= limits.budget {
                    pass.stop = Some(Stop::Budget);
                }
            }
            Ok(FileEnd::Interrupted) => {}
            Err(e) => {
                report.failed_files += 1;
                report
                    .first_error
                    .get_or_insert_with(|| format!("{}: {e}", entry.rel));
            }
        }
    }
    report.bytes = pass.bytes;
    report.stop = pass.stop;
    report.halted = shared.halted();
    report
}
