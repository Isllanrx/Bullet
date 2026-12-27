use super::*;

const LINKED: &str = "data/a.bin";
const EXTRA: &str = "data/characters/ahri/extra.bin";

#[test]
fn a_skin0_that_outgrows_its_slot_takes_the_donor_held_for_a_lesser_bin() {
    let skin0 = bin(SKIN0, &[LINKED], &[], 2_000);
    let exact = skin0.uncompressed_size;
    let mut slots = donors(2, 4_096, 8_192);
    slots.push(slot(AHRI, SKIN0, 0x100, exact + 64, exact));
    slots.push(slot(AHRI, EXTRA, 0x200, 100, 200));
    let hosts = hosts(slots);
    let mut entries = [
        skin0,
        bin(LINKED, &[], &[], 3_000),
        bin(EXTRA, &[], &[], 3_000),
    ];
    let pass = planned(&hosts, &mut entries);
    assert!(pass.plan.placed_entries.contains(&wad_path_hash(SKIN0)));
    assert!(pass.redirects.contains_key(&wad_path_hash(LINKED)));
    assert!(pass.skin0_slots > 0);
}

#[test]
fn a_skin0_that_fits_nowhere_names_its_champion_archive_as_left_without_a_main_skin() {
    let mut slots = donors(2, 4_096, 8_192);
    slots.push(slot(AHRI, SKIN0, 0x100, 2_000, 4_096));
    slots.push(slot(AHRI, SKIN, 0x200, 30_000, 65_536));
    let hosts = hosts(slots);
    let mut entries = [
        bin(SKIN0, &[], &[], 60_000),
        bin(SKIN, &[], &[ASSET], 0),
        entry(ASSET, &text(2_000, 3)),
    ];
    let pass = planned(&hosts, &mut entries);
    assert!(!pass.plan.placed_entries.contains(&wad_path_hash(SKIN0)));
    assert_eq!(
        skin0::left_unplaced(&entries, &pass),
        HashSet::from([PathBuf::from(AHRI)])
    );
}
