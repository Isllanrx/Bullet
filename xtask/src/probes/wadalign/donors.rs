use super::parse_root;
use bullet_wad::hash::wad_path_hash;
use bullet_wad::prop::{entry_references, parse_prop_file};
use bullet_wad::{CompressionType, WadFile};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

const LENDER: &str = "Global.wad.client";
const READ_BYTES: usize = 8 << 20;
const SHOWN: usize = 6;
const GROUP_DEPTH: usize = 4;

#[derive(Default)]
struct Found {
    named_by: HashMap<u64, BTreeSet<(usize, u64)>>,
    names: HashMap<u64, String>,
    bins: usize,
    unreadable: usize,
}

impl Found {
    fn merge(&mut self, other: Self) {
        for (target, by) in other.named_by {
            self.named_by.entry(target).or_default().extend(by);
        }
        self.names.extend(other.names);
        self.bins += other.bins;
        self.unreadable += other.unreadable;
    }
}

fn game_wads(root: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let mut out = Vec::new();
    let mut failed = Vec::new();
    let mut pending = vec![root.join("DATA").join("FINAL")];
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir).and_then(Iterator::collect::<Result<Vec<_>, _>>);
        let entries = entries.unwrap_or_else(|e| {
            failed.push(format!("{}: {e}", dir.display()));
            Vec::new()
        });
        for path in entries.iter().map(std::fs::DirEntry::path) {
            if path.is_dir() {
                pending.push(path);
            } else if path.to_string_lossy().ends_with(".wad.client") {
                out.push(path);
            }
        }
    }
    out.sort();
    (out, failed)
}

fn read_through(path: &Path) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0u8; READ_BYTES];
    while file.read(&mut buffer)? > 0 {}
    Ok(())
}

fn scan_bin(found: &mut Found, lender: &WadFile, at: (usize, u64), data: &[u8]) {
    let Ok(file) = parse_prop_file(data) else {
        found.unreadable += 1;
        return;
    };
    found.bins += 1;
    let mut texts = file.links;
    let mut targets = Vec::new();
    for object in &file.entries {
        let Ok((files, strings)) = entry_references(&object.body) else {
            found.unreadable += 1;
            continue;
        };
        targets.extend(files);
        texts.extend(
            strings
                .iter()
                .map(|s| String::from_utf8_lossy(s).into_owned()),
        );
    }
    for text in texts {
        let hash = wad_path_hash(&text);
        targets.push(hash);
        if lender.contains(hash) || text.to_ascii_lowercase().ends_with(".bin") {
            found.names.entry(hash).or_insert(text);
        }
    }
    for target in targets.into_iter().filter(|t| lender.contains(*t)) {
        found.named_by.entry(target).or_default().insert(at);
    }
}

fn scan_wad(found: &Mutex<Found>, lender: &WadFile, index: usize, wad: &WadFile, workers: usize) {
    let mut hashes: Vec<(usize, u64)> = wad.toc().map(|e| (e.offset, e.path_hash)).collect();
    hashes.sort_unstable();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut part = Found::default();
                while let Some((_, hash)) = hashes.get(next.fetch_add(1, Ordering::Relaxed)) {
                    match wad.read_prefix(*hash, 4) {
                        Ok(Some(head)) if head == b"PROP" || head == b"PTCH" => {}
                        Ok(_) => continue,
                        Err(_) => {
                            part.unreadable += 1;
                            continue;
                        }
                    }
                    match wad.read(*hash) {
                        Ok(Some(data)) => scan_bin(&mut part, lender, (index, *hash), &data),
                        _ => part.unreadable += 1,
                    }
                }
                found
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .merge(part);
            });
        }
    });
}

fn group_of(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    let dirs = parts.len().saturating_sub(1).min(GROUP_DEPTH);
    parts[..dirs].join("/")
}

pub(crate) fn run_wadalign_donors(args: &[String]) {
    let (game_dir, out, _) = parse_root(args);
    let (wads, unlisted) = game_wads(&game_dir);
    let lender_path = wads
        .iter()
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case(LENDER))
        })
        .expect("the lender archive");
    let lender = WadFile::open(lender_path).expect("open the lender archive");
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
    let started = Instant::now();
    let found = Mutex::new(Found::default());
    let failed = Mutex::new(unlisted);
    std::thread::scope(|scope| {
        let (ready, scanned) = sync_channel::<(usize, WadFile)>(2);
        let (wads, failed) = (&wads, &failed);
        scope.spawn(move || {
            for (index, path) in wads.iter().enumerate() {
                let opened = read_through(path)
                    .map_err(|e| e.to_string())
                    .and_then(|()| WadFile::open(path).map_err(|e| e.to_string()));
                match opened {
                    Ok(wad) => {
                        if ready.send((index, wad)).is_err() {
                            break;
                        }
                    }
                    Err(e) => failed
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(format!("{}: {e}", path.display())),
                }
            }
        });
        for (index, wad) in scanned {
            scan_wad(&found, &lender, index, &wad, workers);
            if index % 40 == 0 {
                println!("  {index}/{} {}s", wads.len(), started.elapsed().as_secs());
            }
        }
    });
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    let failed = failed.into_inner().unwrap_or_else(PoisonError::into_inner);
    println!(
        "Reference scan in {}s: wads={} bins={} unreadable={} failed_wads={failed:?}",
        started.elapsed().as_secs(),
        wads.len(),
        found.bins,
        found.unreadable
    );
    report(&wads, &lender, &found, out.as_deref());
    if !failed.is_empty() {
        eprintln!(
            "[FAIL] {} archives or folders were not read; the report is incomplete",
            failed.len()
        );
        std::process::exit(1);
    }
}

fn report(wads: &[PathBuf], lender: &WadFile, found: &Found, out: Option<&Path>) {
    let mut uses: HashMap<usize, usize> = HashMap::new();
    for entry in lender.toc() {
        *uses.entry(entry.offset).or_default() += 1;
    }
    let label = |(wad, bin): (usize, u64)| {
        let wad = wads[wad].file_name().unwrap_or_default().to_string_lossy();
        let bin = found
            .names
            .get(&bin)
            .map_or_else(|| format!("{bin:016x}"), |name| name.to_ascii_lowercase());
        format!("{wad}!{bin}")
    };
    let mut groups: BTreeMap<String, (usize, usize, BTreeSet<String>)> = BTreeMap::new();
    let mut rows = Vec::new();
    for entry in lender.toc() {
        let name = found.names.get(&entry.path_hash);
        let by: Vec<String> = found
            .named_by
            .get(&entry.path_hash)
            .map(|by| by.iter().map(|at| label(*at)).collect())
            .unwrap_or_default();
        let shared = uses.get(&entry.offset).is_some_and(|n| *n > 1);
        let lends = !shared && entry.compression == CompressionType::Zstd;
        let group = name.map_or_else(|| "(no name)".to_owned(), |name| group_of(name));
        if lends {
            let row = groups.entry(group).or_default();
            row.0 += 1;
            row.1 += entry.compressed_size;
            row.2.extend(by.iter().cloned());
        }
        rows.push(serde_json::json!({
            "hash": format!("{:016x}", entry.path_hash),
            "name": name,
            "usz": entry.uncompressed_size,
            "csz": entry.compressed_size,
            "lends": lends,
            "by": by,
        }));
    }
    for (group, (count, bytes, by)) in &groups {
        let shown: Vec<&String> = by.iter().take(SHOWN).collect();
        println!("{count:6} {bytes:11} B {group} <- {} {shown:?}", by.len());
    }
    if let Some(path) = out {
        let text = serde_json::to_vec(&rows).expect("serialize the donor report");
        std::fs::write(path, text).expect("write the donor report");
        println!("Report written to {}", path.display());
    }
}
