use super::*;

fn framed(
    tag: &str,
    file_len: usize,
    offset: u64,
    len: usize,
) -> (Vec<u8>, std::io::Result<Framed>) {
    let path = std::env::temp_dir().join(format!(
        "bullet-frames-{tag}-{}-{}.bin",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let bytes: Vec<u8> = (0..file_len).map(|at| (at % 251) as u8).collect();
    std::fs::write(&path, &bytes).unwrap();
    let read = {
        let mut file = std::fs::File::open(&path).unwrap();
        read_framed(&mut file, bytes.len() as u64, offset, len)
    };
    let _ = std::fs::remove_file(&path); // ignore-ok: test fixture cleanup
    (bytes, read)
}

#[test]
fn a_slot_is_read_together_with_the_rest_of_its_pages() {
    let (bytes, read) = framed("mid", 3 * 4096, 4396, 5000);
    let (lead, original, tail) = read.unwrap();
    assert_eq!(lead, bytes[4096..4396]);
    assert_eq!(original, bytes[4396..9396]);
    assert_eq!(tail, bytes[9396..12288]);
}

#[test]
fn a_slot_that_fills_whole_pages_has_no_frame() {
    let (bytes, read) = framed("aligned", 3 * 4096, 4096, 8192);
    let (lead, original, tail) = read.unwrap();
    assert!(lead.is_empty());
    assert!(tail.is_empty());
    assert_eq!(original, bytes[4096..]);
}

#[test]
fn the_frame_of_the_last_slot_stops_at_the_end_of_the_file() {
    let (bytes, read) = framed("eof", 5000, 4200, 100);
    let (lead, original, tail) = read.unwrap();
    assert_eq!(lead, bytes[4096..4200]);
    assert_eq!(original, bytes[4200..4300]);
    assert_eq!(tail, bytes[4300..]);
}

#[test]
fn a_slot_that_ends_past_the_file_is_an_error() {
    let (_, read) = framed("past", 5000, 4950, 51);
    assert_eq!(read.unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
    let (_, read) = framed("overflow", 5000, u64::MAX - 10, 100);
    assert_eq!(read.unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
}

#[test]
fn a_cancelled_plan_stops_before_it_opens_the_next_game_file() {
    let missing = std::env::temp_dir().join("bullet-frames-no-such-file.wad.client");
    let placement = || Placement {
        wad_path: missing.clone(),
        data_offset: 0,
        checksum: 0,
        chunk: vec![0u8; 16],
    };
    let cancelled = build_wad_patches(vec![placement()], &AtomicBool::new(true));
    assert!(
        matches!(cancelled, Err(InjectError::Cancelled)),
        "{cancelled:?}"
    );
    let running = build_wad_patches(vec![placement()], &AtomicBool::new(false));
    assert!(matches!(running, Err(InjectError::Io(_))), "{running:?}");
}
