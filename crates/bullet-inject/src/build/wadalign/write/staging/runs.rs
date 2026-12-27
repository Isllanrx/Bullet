use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};

use super::super::PAGE_BYTES;

pub(super) struct Piece<'a> {
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) bytes: Option<&'a [u8]>,
    pub(super) lead: &'a [u8],
    pub(super) tail: &'a [u8],
}

fn out_of_range(offset: u64) -> Error {
    Error::new(
        ErrorKind::InvalidInput,
        format!("the range at offset {offset} does not fit the prepared file"),
    )
}

fn framed(start: u64, end: u64, pieces: &[Piece<'_>]) -> bool {
    let mut covered = start;
    for piece in pieces {
        let whole = piece
            .bytes
            .is_some_and(|bytes| bytes.len() as u64 == piece.len);
        let Some(from) = piece.offset.checked_sub(piece.lead.len() as u64) else {
            return false;
        };
        let to = piece
            .offset
            .saturating_add(piece.len)
            .saturating_add(piece.tail.len() as u64);
        if !whole || from < start || from > covered || to > end {
            return false;
        }
        covered = covered.max(to);
    }
    covered >= end
}

fn place(buffer: &mut [u8], start: u64, at: u64, bytes: &[u8]) -> Result<()> {
    let from = at
        .checked_sub(start)
        .and_then(|from| usize::try_from(from).ok())
        .ok_or_else(|| out_of_range(at))?;
    buffer
        .get_mut(from..from.saturating_add(bytes.len()))
        .ok_or_else(|| out_of_range(at))?
        .copy_from_slice(bytes);
    Ok(())
}

fn write_run(
    source: &mut File,
    target: &mut File,
    start: u64,
    end: u64,
    pieces: &[Piece<'_>],
) -> Result<bool> {
    let len = usize::try_from(end - start).map_err(|_| out_of_range(start))?;
    let mut buffer = vec![0u8; len];
    let framed = framed(start, end, pieces);
    if framed {
        for piece in pieces {
            let lead = piece
                .offset
                .checked_sub(piece.lead.len() as u64)
                .ok_or_else(|| out_of_range(piece.offset))?;
            place(&mut buffer, start, lead, piece.lead)?;
            place(&mut buffer, start, piece.offset + piece.len, piece.tail)?;
        }
    } else {
        source.seek(SeekFrom::Start(start))?;
        source.read_exact(&mut buffer)?;
    }
    for piece in pieces {
        if let Some(bytes) = piece.bytes {
            place(&mut buffer, start, piece.offset, bytes)?;
        }
    }
    target.seek(SeekFrom::Start(start))?;
    target.write_all(&buffer)?;
    Ok(framed)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Runs {
    pub(super) spans: usize,
    pub(super) read: usize,
}

pub(super) fn write_runs(
    source: &mut File,
    target: &mut File,
    mut pieces: Vec<Piece<'_>>,
) -> Result<Runs> {
    let limit = target.metadata()?.len();
    pieces.retain(|piece| piece.len > 0);
    pieces.sort_by_key(|piece| piece.offset);
    let mut spans: Vec<(u64, u64, usize)> = Vec::new();
    for (position, piece) in pieces.iter().enumerate() {
        let end = piece
            .offset
            .checked_add(piece.len)
            .filter(|end| *end <= limit)
            .ok_or_else(|| out_of_range(piece.offset))?;
        let start = piece.offset - piece.offset % PAGE_BYTES;
        let end = end
            .div_ceil(PAGE_BYTES)
            .saturating_mul(PAGE_BYTES)
            .min(limit);
        match spans.last_mut() {
            Some(span) if start <= span.1 => span.1 = span.1.max(end),
            _ => spans.push((start, end, position)),
        }
    }
    let mut runs = Runs {
        spans: spans.len(),
        read: 0,
    };
    for (number, (start, end, first)) in spans.iter().enumerate() {
        let last = spans.get(number + 1).map_or(pieces.len(), |next| next.2);
        let members = pieces.get(*first..last).unwrap_or_default();
        if !write_run(source, target, *start, *end, members)? {
            runs.read += 1;
        }
    }
    Ok(runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: u8 = 0xEE;
    const STALE: u8 = 0x00;

    fn piece<'a>(offset: u64, bytes: &'a [u8], lead: &'a [u8], tail: &'a [u8]) -> Piece<'a> {
        Piece {
            offset,
            len: bytes.len() as u64,
            bytes: Some(bytes),
            lead,
            tail,
        }
    }

    fn run(tag: &str, len: usize, pieces: Vec<Piece<'_>>) -> (Vec<u8>, Result<Runs>) {
        let dir = std::env::temp_dir().join(format!(
            "bullet-runs-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("game"), vec![GAME; len]).unwrap();
        std::fs::write(dir.join("copy"), vec![STALE; len]).unwrap();
        let runs = {
            let mut source = File::open(dir.join("game")).unwrap();
            let mut target = File::options().write(true).open(dir.join("copy")).unwrap();
            write_runs(&mut source, &mut target, pieces)
        };
        let written = std::fs::read(dir.join("copy")).unwrap();
        let _ = std::fs::remove_dir_all(&dir); // ignore-ok: test fixture cleanup
        (written, runs)
    }

    fn all(bytes: &[u8], value: u8) -> bool {
        bytes.iter().all(|byte| *byte == value)
    }

    #[test]
    fn a_framed_slot_writes_its_pages_without_reading_the_game_file() {
        let (chunk, lead, tail) = ([7u8; 100], [1u8; 300], [2u8; 3696]);
        let (written, runs) = run("framed", 8192, vec![piece(300, &chunk, &lead, &tail)]);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 0 });
        assert_eq!(&written[..300], &lead);
        assert_eq!(&written[300..400], &chunk);
        assert_eq!(&written[400..4096], &tail);
        assert!(all(&written[4096..], STALE));
    }

    #[test]
    fn a_slot_without_frames_takes_the_rest_of_its_pages_from_the_game_file() {
        let chunk = [7u8; 100];
        let (written, runs) = run("unframed", 8192, vec![piece(300, &chunk, &[], &[])]);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 1 });
        assert!(all(&written[..300], GAME));
        assert_eq!(&written[300..400], &chunk);
        assert!(all(&written[400..4096], GAME));
        assert!(all(&written[4096..], STALE));
    }

    #[test]
    fn frames_that_leave_a_gap_or_leave_the_pages_fall_back_to_the_game_file() {
        let (chunk, lead, tail) = ([7u8; 100], [1u8; 300], [2u8; 3696]);
        let short = piece(300, &chunk, &lead[..299], &tail);
        let (written, runs) = run("gap", 8192, vec![short]);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 1 });
        assert!(all(&written[..300], GAME));
        assert!(all(&written[400..4096], GAME));

        let long_tail = [2u8; 3697];
        let (written, runs) = run("past", 8192, vec![piece(300, &chunk, &lead, &long_tail)]);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 1 });
        assert!(all(&written[400..4096], GAME));
        assert!(all(&written[4096..], STALE));

        let long_lead = [1u8; 301];
        let (written, runs) = run("before", 8192, vec![piece(300, &chunk, &long_lead, &tail)]);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 1 });
        assert!(all(&written[..300], GAME));
    }

    #[test]
    fn the_last_page_is_framed_up_to_the_end_of_the_file() {
        let (chunk, lead, tail) = ([7u8; 100], [1u8; 104], [2u8; 700]);
        let (written, runs) = run("eof", 5000, vec![piece(4200, &chunk, &lead, &tail)]);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 0 });
        assert!(all(&written[..4096], STALE));
        assert_eq!(&written[4096..4200], &lead);
        assert_eq!(&written[4200..4300], &chunk);
        assert_eq!(&written[4300..], &tail);
    }

    #[test]
    fn two_framed_slots_in_one_page_keep_both_new_contents() {
        let (first, second) = ([7u8; 100], [9u8; 50]);
        let (near_lead, near_tail) = ([1u8; 100], [1u8; 3896]);
        let (far_lead, far_tail) = ([1u8; 1000], [1u8; 3046]);
        let pieces = vec![
            piece(1000, &second, &far_lead, &far_tail),
            piece(100, &first, &near_lead, &near_tail),
        ];
        let (written, runs) = run("pair", 4096, pieces);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 0 });
        assert!(all(&written[..100], 1));
        assert_eq!(&written[100..200], &first);
        assert!(all(&written[200..1000], 1));
        assert_eq!(&written[1000..1050], &second);
        assert!(all(&written[1050..], 1));
    }

    #[test]
    fn a_range_copied_back_from_the_game_file_always_reads_it() {
        let (chunk, lead, tail) = ([7u8; 100], [1u8; 300], [2u8; 3696]);
        let copied_back = Piece {
            offset: 2000,
            len: 10,
            bytes: None,
            lead: &[],
            tail: &[],
        };
        let pieces = vec![piece(300, &chunk, &lead, &tail), copied_back];
        let (written, runs) = run("repair", 4096, pieces);
        assert_eq!(runs.unwrap(), Runs { spans: 1, read: 1 });
        assert!(all(&written[..300], GAME));
        assert_eq!(&written[300..400], &chunk);
        assert!(all(&written[2000..2010], GAME));
    }

    #[test]
    fn a_slot_past_the_end_of_the_prepared_file_is_refused() {
        let chunk = [7u8; 100];
        let (written, runs) = run("range", 4096, vec![piece(4000, &chunk, &[], &[])]);
        assert_eq!(runs.unwrap_err().kind(), ErrorKind::InvalidInput);
        assert!(all(&written, STALE));
    }
}
