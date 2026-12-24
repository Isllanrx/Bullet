use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write};

const PAGE_BYTES: u64 = 4096;

pub(super) struct Piece<'a> {
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) bytes: Option<&'a [u8]>,
}

fn out_of_range(offset: u64) -> Error {
    Error::new(
        ErrorKind::InvalidInput,
        format!("the range at offset {offset} does not fit the prepared file"),
    )
}

fn write_run(
    source: &mut File,
    target: &mut File,
    start: u64,
    end: u64,
    pieces: &[Piece<'_>],
) -> Result<()> {
    let len = usize::try_from(end - start).map_err(|_| out_of_range(start))?;
    let mut buffer = vec![0u8; len];
    source.seek(SeekFrom::Start(start))?;
    source.read_exact(&mut buffer)?;
    for piece in pieces {
        let Some(bytes) = piece.bytes else {
            continue;
        };
        let at = usize::try_from(piece.offset - start).map_err(|_| out_of_range(piece.offset))?;
        buffer
            .get_mut(at..at.saturating_add(bytes.len()))
            .ok_or_else(|| out_of_range(piece.offset))?
            .copy_from_slice(bytes);
    }
    target.seek(SeekFrom::Start(start))?;
    target.write_all(&buffer)
}

pub(super) fn write_runs(
    source: &mut File,
    target: &mut File,
    mut pieces: Vec<Piece<'_>>,
) -> Result<usize> {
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
    for (number, (start, end, first)) in spans.iter().enumerate() {
        let last = spans.get(number + 1).map_or(pieces.len(), |next| next.2);
        let members = pieces.get(*first..last).unwrap_or_default();
        write_run(source, target, *start, *end, members)?;
    }
    Ok(spans.len())
}
