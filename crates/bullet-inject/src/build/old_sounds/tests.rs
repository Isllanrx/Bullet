use super::*;

fn bank(header: &[u32], index: &[u8], sounds: &[u8], more: &[u8]) -> Vec<u8> {
    let header: Vec<u8> = header.iter().flat_map(|n| n.to_le_bytes()).collect();
    let mut out = Vec::new();
    push_chunk(&mut out, HEADER, &header).expect("header");
    push_chunk(&mut out, INDEX, index).expect("index");
    push_chunk(&mut out, SOUNDS, sounds).expect("sounds");
    out.extend_from_slice(more);
    out
}

fn current() -> Vec<u8> {
    bank(&[145, 77, 5, 16, 250, 0, 9, 9], &[1; 12], b"game", &[])
}

#[test]
fn an_old_bank_keeps_its_sounds_under_the_header_of_the_game() {
    for sounds_listed in 1..6 {
        let index = vec![7; 12 * sounds_listed];
        let old = bank(&[134, 0, 5, 0, 250], &index, b"mod sounds", &[]);
        let new = with_current_header(&old, &current(), None).expect("converted");
        let parsed = sounds_only(&new).expect("bank");
        assert_eq!(number_at(parsed.header, 0), Some(145));
        assert_eq!(number_at(parsed.header, 4), Some(77));
        assert_eq!(parsed.index, index);
        assert_eq!(parsed.sounds, b"mod sounds");
        assert_eq!((new.len() - parsed.sounds.len()) % SOUND_ALIGNMENT, 0);
    }
}

#[test]
fn a_bank_of_the_same_version_without_an_id_gets_the_one_of_the_game() {
    let old = bank(&[145, 0, 5, 0, 250], &[7; 12], b"mod", &[]);
    assert!(with_current_header(&old, &current(), None).is_some());
}

#[test]
fn a_current_a_newer_or_an_event_bank_is_left_as_it_is() {
    let same = bank(&[145, 8, 5, 0, 250], &[7; 12], b"mod", &[]);
    assert_eq!(with_current_header(&same, &current(), None), None);
    let newer = bank(&[150, 0, 5, 0, 250], &[7; 12], b"mod", &[]);
    assert_eq!(with_current_header(&newer, &current(), None), None);
    let events = bank(&[134, 0, 5, 0, 250], &[7; 12], b"mod", b"HIRC\0\0\0\0");
    assert_eq!(with_current_header(&events, &current(), None), None);
}

#[test]
fn a_cut_bank_is_refused() {
    let old = bank(&[134, 0, 5, 0, 250], &[7; 12], b"mod sounds", &[]);
    for len in 0..old.len() {
        assert_eq!(with_current_header(&old[..len], &current(), None), None);
    }
    assert_eq!(
        with_current_header(&old, b"BKHD\xff\xff\xff\xff", None),
        None
    );
}

#[test]
fn a_bank_at_a_path_of_its_own_gets_an_id_of_its_own() {
    let old = bank(&[134, 0, 5, 0, 250], &[7; 12], b"mod", &[]);
    let new = with_current_header(&old, &current(), Some(1234)).expect("converted");
    let parsed = sounds_only(&new).expect("bank");
    assert_eq!(number_at(parsed.header, 0), Some(145));
    assert_eq!(number_at(parsed.header, 4), Some(1234));
    assert_eq!(parsed.sounds, b"mod");
}

#[test]
fn the_bank_of_a_champion_is_found_from_its_archive() {
    let zed = "assets/sounds/wwise2016/sfx/characters/zed/skins/base/zed_base_sfx_audio.bnk";
    assert_eq!(champion_bank("Zed.wad.client"), wad_path_hash(zed));
}
