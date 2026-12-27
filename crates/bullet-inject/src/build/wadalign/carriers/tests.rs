use super::*;
use crate::build::wadalign::borrow::UNLOADED_DONOR_PATHS;
use crate::build::wadalign::host_index::HostSlot;
use crate::build::wadalign::stats::Failure;
use bullet_wad::align::slots_from_wad;
use bullet_wad::hash::{content_checksum, wad_path_hash};
use bullet_wad::prop::{PropEntry, PropFile, parse_prop_file, serialize_prop_file};
use bullet_wad::wad::CompressionType;
use bullet_wad::writer::Payload;
use bullet_wad::{WadFile, WadWriter, WriterEntry};
use std::path::PathBuf;
use std::sync::Arc;

const JAX: &str = "Champions/Jax.wad.client";
const MAP: &str = "Maps/Shipping/Map11.wad.client";
const GLOBAL: &str = "Global.wad.client";
const SKIN0: &str = "data/characters/jax/skins/skin0.bin";
const SKIN7: &str = "data/characters/jax/skins/skin7.bin";
const SHARED_BIN: &str = "data/characters/jax/jax_multi.bin";
const ROOT: &str = "data/characters/jax/jax.bin";
const BODY: &str = "assets/characters/jax/skins/base/body.tex";
const WEAPON: &str = "assets/characters/jax/skins/base/weapon.tex";
const FILE_LEN: usize = 6000;

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed ^ 0x9E37_79B9_7F4A_7C15;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

fn text(len: usize, seed: u64) -> Vec<u8> {
    noise(len, seed).iter().map(|b| b'a' + b % 26).collect()
}

fn field(key_hash: u32, kind: u8, value: &[u8]) -> PropEntry {
    let mut body = Vec::new();
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&0xAAAA_AAAAu32.to_le_bytes());
    body.push(kind);
    body.extend_from_slice(value);
    PropEntry {
        class_hash: 0x3000,
        key_hash,
        body,
    }
}

fn bin(links: &[&str], files: &[&str], filler: usize) -> Vec<u8> {
    let mut entries: Vec<PropEntry> = files
        .iter()
        .zip(1u32..)
        .map(|(file, key)| field(key, 18, &wad_path_hash(file).to_le_bytes()))
        .collect();
    let mut value = u16::try_from(filler).expect("len").to_le_bytes().to_vec();
    value.extend_from_slice(&text(filler, 5));
    entries.push(field(0x900, 16, &value));
    serialize_prop_file(&PropFile {
        version: 3,
        links: links.iter().map(|link| (*link).to_owned()).collect(),
        entries,
    })
    .expect("serialize")
}

fn string_bin(file: &str, filler: usize) -> Vec<u8> {
    let mut parsed = parse_prop_file(&bin(&[], &[], filler)).expect("parse");
    let mut value = u16::try_from(file.len())
        .expect("len")
        .to_le_bytes()
        .to_vec();
    value.extend_from_slice(file.as_bytes());
    parsed.entries.push(field(0x901, 16, &value));
    serialize_prop_file(&parsed).expect("serialize")
}

struct Game {
    root: PathBuf,
    archives: HashMap<&'static str, WadWriter>,
}

impl Drop for Game {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root); // ignore-ok: fixture cleanup
    }
}

impl Game {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("bullet_carriers_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root); // ignore-ok: fixture may not exist yet
        let mut game = Self {
            root,
            archives: HashMap::new(),
        };
        for (path, seed) in UNLOADED_DONOR_PATHS[..6].iter().zip(100..) {
            game.put(GLOBAL, path, &noise(20_000, seed));
        }
        game
    }

    fn store(&mut self, archive: &'static str, path: &str, payload: &[u8], chunks: u8) {
        let level = if path.ends_with(".bin") { -7 } else { 3 };
        let stored = zstd::bulk::compress(payload, level).expect("compress");
        self.archives.entry(archive).or_default().insert(
            wad_path_hash(path),
            WriterEntry {
                kind: if chunks > 0 { 4 } else { 3 },
                subchunk_count: chunks,
                first_subchunk: 0,
                uncompressed_size: payload.len() as u64,
                checksum: content_checksum(&stored),
                payload: Payload::Memory(Arc::from(stored)),
            },
        );
    }

    fn put(&mut self, archive: &'static str, path: &str, payload: &[u8]) {
        self.store(archive, path, payload, 0);
    }

    fn chunked(&mut self, archive: &'static str, path: &str) {
        self.store(archive, path, &noise(FILE_LEN, wad_path_hash(path)), 1);
    }

    fn mount(&self, archive: &str) -> PathBuf {
        self.root.join("DATA/FINAL").join(archive)
    }

    fn write(&self) -> HostIndex {
        let mut hosts = HostIndex::new();
        for (name, writer) in &self.archives {
            let path = self.mount(name);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(&path, writer.to_bytes().expect("wad")).expect("write");
            let wad = WadFile::open_toc_only(&path).expect("toc");
            let slots = slots_from_wad(&wad).into_iter().map(|slot| HostSlot {
                wad_path: path.clone(),
                path_hash: slot.path_hash,
                data_offset: slot.data_offset,
                spec: slot.spec,
                shared: slot.shared,
            });
            let file = path.file_name().and_then(|n| n.to_str()).expect("name");
            hosts.insert(bullet_wad::hash::mount_name(file), slots.collect());
        }
        hosts
    }

    fn replacing(&self, archive: &str, path: &str, payload: Vec<u8>) -> ModEntry {
        ModEntry {
            path: path.to_owned(),
            hash: wad_path_hash(path),
            game_wad: Some(self.mount(archive)),
            checksum: content_checksum(&payload),
            uncompressed_size: payload.len(),
            data: payload,
            compression: CompressionType::Raw,
        }
    }

    fn texture(&self, path: &str) -> ModEntry {
        self.replacing(JAX, path, noise(FILE_LEN, 77 + wad_path_hash(path)))
    }

    fn plan(&self, hosts: &HostIndex, entries: Vec<ModEntry>) -> Planned {
        self.plan_around(hosts, entries, &[])
    }

    fn plan_around(
        &self,
        hosts: &HostIndex,
        mut entries: Vec<ModEntry>,
        taken: &[(PathBuf, u64)],
    ) -> Planned {
        stats::begin();
        let count = entries.len();
        let cancel = AtomicBool::new(false);
        let mut first = plan::compute(hosts, &entries, &cancel).expect("plan");
        first.used.extend(taken.iter().cloned());
        let (pass, outcome) =
            plan_with_game_bins(&self.root, hosts, &mut entries, first, &cancel).expect("pass");
        assert_eq!(
            entries.len(),
            count,
            "no game BIN stays among the mod's entries"
        );
        let stats = stats::finish();
        Planned {
            pass,
            outcome,
            reads: stats.carrier_reads,
            failures: stats.failures(Failure::GameRead),
        }
    }
}

struct Planned {
    pass: BorrowPass,
    outcome: Outcome,
    reads: u64,
    failures: u64,
}

impl Planned {
    fn redirected(&self, path: &str) -> bool {
        self.pass.redirects.contains_key(&wad_path_hash(path))
    }

    fn slots(&self) -> Vec<(PathBuf, u64, &[u8])> {
        let own = self.pass.plan.placements.iter();
        let mut slots: Vec<_> = own
            .chain(&self.pass.borrowed)
            .map(|p| (p.wad_path.clone(), p.data_offset, p.chunk.as_slice()))
            .collect();
        slots.sort();
        slots
    }

    fn written(&self, hosts: &HostIndex, path: &str) -> Vec<Vec<u8>> {
        let hash = wad_path_hash(path);
        let slots = hosts.values().flatten().filter(|s| s.path_hash == hash);
        let mut found = Vec::new();
        for slot in slots {
            for (wad, offset, chunk) in self.slots() {
                if wad == slot.wad_path && offset == slot.data_offset {
                    found.push(zstd::decode_all(chunk).expect("decode"));
                }
            }
        }
        found
    }

    fn lost(&self) -> Vec<(&str, Lost)> {
        let lost = self.outcome.lost.iter();
        lost.map(|(name, why)| (name.as_str(), *why)).collect()
    }
}

fn names(payload: &[u8], path: &str) -> bool {
    let refs = wanted::BinRefs::of(payload).expect("refs");
    refs.names().any(|name| name == wad_path_hash(path))
}

mod behavior;
