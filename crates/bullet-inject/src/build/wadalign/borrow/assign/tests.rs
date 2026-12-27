use super::matching::Matching;
use super::*;
use crate::build::wadalign::host_index::{HostIndex, HostSlot};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (mixed ^ (mixed >> 31)) % limit
    }
}

fn hostable(items: &[usize], edges: &[Vec<usize>], taken: &mut Vec<usize>) -> bool {
    let Some((first, rest)) = items.split_first() else {
        return true;
    };
    edges[*first].iter().any(|slot| {
        if taken.contains(slot) {
            return false;
        }
        taken.push(*slot);
        let done = hostable(rest, edges, taken);
        taken.pop();
        done
    })
}

fn best(edges: &[Vec<usize>]) -> Vec<usize> {
    let mut kept: Vec<usize> = Vec::new();
    for item in 0..edges.len() {
        kept.push(item);
        if !hostable(&kept, edges, &mut Vec::new()) {
            kept.pop();
        }
    }
    kept
}

fn largest(edges: &[Vec<usize>]) -> usize {
    (0u32..1 << edges.len())
        .map(|set| {
            (0..edges.len())
                .filter(|item| set >> item & 1 == 1)
                .collect::<Vec<_>>()
        })
        .filter(|items| hostable(items, edges, &mut Vec::new()))
        .map(|items| items.len())
        .max()
        .unwrap_or(0)
}

#[test]
fn the_assignment_matches_a_brute_force_search_on_small_cases() {
    let mut random = Random(42);
    for case in 0..600 {
        let slots = 1 + random.below(6);
        let edges: Vec<Vec<usize>> = (0..1 + random.below(7))
            .map(|_| {
                (0..slots)
                    .filter(|_| random.below(3) == 0)
                    .map(|slot| usize::try_from(slot).expect("small"))
                    .collect()
            })
            .collect();
        let mut matching = Matching::default();
        for item in 0..edges.len() {
            if matching.place(item, &edges).is_ok() {
                assert!(matching.slot_of(item).is_some(), "case {case}");
            }
        }
        let placed: Vec<usize> = (0..edges.len())
            .filter(|item| matching.slot_of(*item).is_some())
            .collect();
        for item in &placed {
            let slot = matching.slot_of(*item).expect("placed");
            assert!(edges[*item].contains(&slot), "case {case}");
            assert_eq!(matching.item_of(slot), Some(*item), "case {case}");
        }
        assert_eq!(placed, best(&edges), "case {case}: {edges:?}");
        assert_eq!(placed.len(), largest(&edges), "case {case}: {edges:?}");
    }
}

#[test]
fn a_freed_item_gives_its_slot_back() {
    let edges = vec![vec![0], vec![0]];
    let mut matching = Matching::default();
    assert!(matching.place(0, &edges).is_ok());
    assert_eq!(matching.place(1, &edges), Err(vec![1, 0]));
    matching.free(0);
    assert!(matching.place(1, &edges).is_ok());
    assert_eq!(matching.item_of(0), Some(1));
}

#[test]
fn a_slot_too_small_for_the_real_chunk_refuses_every_equal_or_smaller_one() {
    let spec = |csz: usize, usz: usize| SlotSpec {
        csz,
        usz,
        checksum: 0,
        kind: CompressionType::Zstd,
    };
    let specs = [
        spec(5_000, 65_536),
        spec(4_000, 65_536),
        spec(6_000, 65_536),
        spec(4_000, 70_000),
    ];
    let slots: Vec<HostSlot> = specs
        .iter()
        .zip(1u64..)
        .map(|(spec, i)| HostSlot {
            wad_path: "Global.wad.client".into(),
            path_hash: i,
            data_offset: i << 20,
            spec: *spec,
            shared: false,
        })
        .collect();
    let donors = (1..=4).map(|i| (i, format!("data/{i}.tex"))).collect();
    let hosts = HostIndex::from([("global".to_owned(), slots)]);
    let pool = CandidatePool::from_index(&hosts, &HashMap::new(), &donors);
    let payload = vec![7u8; 1_000];
    let items = [Item {
        payload: &payload,
        ext: None,
        dummy_index: 0,
    }];
    let cancel = AtomicBool::new(false);
    let mut assignment = Assignment::new(&pool, &items, &cancel);
    assignment.refuse_no_larger(0, specs[0]);
    let mut open: Vec<(usize, usize)> = assignment.fitting[0]
        .iter()
        .filter(|at| !assignment.refused.contains(&(0, **at)))
        .map(|at| (pool.slot(*at).spec.csz, pool.slot(*at).spec.usz))
        .collect();
    open.sort_unstable();
    assert_eq!(open, vec![(4_000, 70_000), (6_000, 65_536)]);
}

#[test]
fn a_cancelled_assignment_compresses_nothing_and_takes_no_slot() {
    let slots = (1..=2)
        .map(|i| HostSlot {
            wad_path: "Global.wad.client".into(),
            path_hash: i,
            data_offset: i << 20,
            spec: SlotSpec {
                csz: 5_000,
                usz: 65_536,
                checksum: 0,
                kind: CompressionType::Zstd,
            },
            shared: false,
        })
        .collect();
    let donors = (1..=2).map(|i| (i, format!("data/{i}.tex"))).collect();
    let hosts = HostIndex::from([("global".to_owned(), slots)]);
    let pool = CandidatePool::from_index(&hosts, &HashMap::new(), &donors);
    let payload = vec![7u8; 1_000];
    let items = [Item {
        payload: &payload,
        ext: None,
        dummy_index: 0,
    }];
    let cancel = AtomicBool::new(true);

    let mut assignment = Assignment::new(&pool, &items, &cancel);
    assert_eq!(assignment.frames[0].len, usize::MAX);
    assert!(assignment.solve().is_empty());
    assert_eq!(assignment.matching.slot_of(0), None);
}
