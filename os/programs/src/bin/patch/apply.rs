//! Match hunks against source lines and produce replacement and reject bytes.
use alloc::vec::Vec;
use dcpu32_programs::io::number;
use dcpu32_user::{EINVAL, ENOMEM};
use super::parse::{Ed, Hunk, Row, extend, push};

pub(super) struct ResultFiles {
    pub(super) content: Vec<u8>,
    pub(super) rejects: Vec<u8>,
}

pub(super) fn lines(data: &[u8]) -> Result<Vec<&[u8]>, u32> {
    let mut result = Vec::new();
    for line in data.split_inclusive(|&byte| byte == b'\n') {
        push(&mut result, line)?;
    }
    Ok(result)
}

pub(super) fn reverse(hunks: &mut [Hunk<'_>]) {
    for hunk in hunks {
        core::mem::swap(&mut hunk.old, &mut hunk.new);
        core::mem::swap(&mut hunk.before, &mut hunk.after);
    }
}

pub(super) fn appears_reversed(data: &[u8], hunk: &Hunk<'_>, relaxed: bool) -> Result<bool, u32> {
    if hunk.after.is_empty() {
        return Ok(false);
    }
    let source = lines(data)?;
    Ok(locate(&source, &hunk.before, hunk.old, 0, relaxed).is_none()
        && locate(&source, &hunk.after, hunk.new, 0, relaxed).is_some())
}

pub(super) fn apply(
    data: &[u8], hunks: &[Hunk<'_>], relaxed: bool, skip_applied: bool, define: Option<&[u8]>,
) -> Result<ResultFiles, u32> {
    let source = lines(data)?;
    let mut result = ResultFiles { content: Vec::new(), rejects: Vec::new() };
    let mut cursor = 0;
    let mut displacement = 0isize;
    for hunk in hunks {
        let expected = hunk.old.saturating_add_signed(displacement);
        if skip_applied && hunk.before.is_empty() && !hunk.after.is_empty()
            && matches_at(&source, &hunk.after, expected, 0, 0, relaxed)
        {
            continue;
        }
        let Some(at) = locate(&source, &hunk.before, expected, cursor, relaxed) else {
            if !skip_applied || hunk.after.is_empty()
                || locate(&source, &hunk.after, expected, cursor, relaxed).is_none()
            {
                reject(&mut result.rejects, hunk)?;
            }
            continue;
        };
        for source_line in &source[cursor..at] {
            extend(&mut result.content, source_line)?;
        }
        let end = at + hunk.before.len();
        write_hunk(&mut result.content, &source[at..end], hunk, define)?;
        cursor = end;
        displacement = (at as isize).saturating_sub(hunk.old as isize);
    }
    for line in &source[cursor..] {
        extend(&mut result.content, line)?;
    }
    Ok(result)
}

fn locate(source: &[&[u8]], rows: &[Row<'_>], expected: usize, first: usize, relaxed: bool) -> Option<usize> {
    let last = source.len().checked_sub(rows.len())?;
    if first > last {
        return None;
    }
    if rows.is_empty() {
        return (first..=last).contains(&expected).then_some(expected);
    }
    let expected = expected.clamp(first, last);
    let front = rows.iter().take_while(|row| row.context).count();
    let back = rows.iter().rev().take_while(|row| row.context).count();
    for fuzz in 0..=2.min(front.max(back)) {
        let (skip_front, skip_back) = (front.min(fuzz), back.min(fuzz));
        for distance in 0..=expected.abs_diff(first).max(expected.abs_diff(last)) {
            for at in [expected.checked_add(distance), expected.checked_sub(distance)].into_iter().flatten() {
                if (first..=last).contains(&at) && matches_at(source, rows, at, skip_front, skip_back, relaxed) {
                    return Some(at);
                }
            }
        }
    }
    None
}

fn matches_at(
    source: &[&[u8]], rows: &[Row<'_>], at: usize, front: usize, back: usize, relaxed: bool,
) -> bool {
    let Some(end) = at.checked_add(rows.len()) else { return false };
    let Some(slice) = source.get(at..end) else { return false };
    let end = rows.len().saturating_sub(back).max(front);
    slice[front..end].iter().zip(&rows[front..end]).all(|(value, row)| {
        if relaxed { blanks(value).eq(blanks(row.bytes)) } else { *value == row.bytes }
    })
}

fn blanks(bytes: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let mut blank = false;
    bytes.iter().filter_map(move |&byte| {
        let current = matches!(byte, b' ' | b'\t');
        let repeated = current && blank;
        blank = current;
        (!repeated).then_some(if current { b' ' } else { byte })
    })
}

fn write_hunk(
    out: &mut Vec<u8>, actual: &[&[u8]], hunk: &Hunk<'_>, define: Option<&[u8]>,
) -> Result<(), u32> {
    let mut old = 0;
    let mut new = 0;
    loop {
        let old_end = hunk.before[old..].iter().position(|row| row.context)
            .map_or(hunk.before.len(), |index| old + index);
        let new_end = hunk.after[new..].iter().position(|row| row.context)
            .map_or(hunk.after.len(), |index| new + index);
        let removed = &actual[old..old_end];
        let inserted = &hunk.after[new..new_end];
        if let Some(name) = define.filter(|_| !removed.is_empty() || !inserted.is_empty()) {
            extend(out, if removed.is_empty() { b"#ifdef " } else { b"#ifndef " })?;
            extend(out, name)?;
            extend(out, b"\n")?;
            for line in removed { extend(out, line)?; }
            if !removed.is_empty() && !inserted.is_empty() {
                extend(out, b"#else\n")?;
            }
            for row in inserted { extend(out, row.bytes)?; }
            extend(out, b"#endif\n")?;
        } else {
            for row in inserted { extend(out, row.bytes)?; }
        }
        match (actual.get(old_end), hunk.after.get(new_end)) {
            (Some(line), Some(_)) => extend(out, line)?,
            (None, None) => break,
            _ => return Err(EINVAL),
        }
        old = old_end + 1;
        new = new_end + 1;
    }
    Ok(())
}

fn reject(out: &mut Vec<u8>, hunk: &Hunk<'_>) -> Result<(), u32> {
    extend(out, b"***************\n")?;
    reject_side(out, b"*** ", b" ****\n", hunk.old, &hunk.before, b"- ", hunk.after.is_empty())?;
    reject_side(out, b"--- ", b" ----\n", hunk.new, &hunk.after, b"+ ", hunk.before.is_empty())
}

fn reject_side(
    out: &mut Vec<u8>, header: &[u8], tail: &[u8], at: usize, rows: &[Row<'_>],
    mark: &[u8], one_sided: bool,
) -> Result<(), u32> {
    extend(out, header)?;
    let start = at.saturating_add(usize::from(!rows.is_empty()));
    extend(out, number(start as u64, &mut [0; 20]))?;
    if rows.len() > 1 {
        extend(out, b",")?;
        extend(out, number(at.saturating_add(rows.len()) as u64, &mut [0; 20]))?;
    }
    extend(out, tail)?;
    for row in rows {
        extend(out, if row.context { b"  " } else if one_sided { mark } else { b"! " })?;
        extend(out, row.bytes)?;
        if !row.bytes.ends_with(b"\n") {
            extend(out, b"\n\\ No newline at end of file\n")?;
        }
    }
    Ok(())
}

pub(super) fn ed<'a>(data: &'a [u8], commands: &[Ed<'a>]) -> Result<ResultFiles, u32> {
    let mut source = lines(data)?;
    let mut result = ResultFiles { content: Vec::new(), rejects: Vec::new() };
    let mut cursor = 0;
    for command in commands {
        match command {
            Ed::Edit { at, remove, rows } => {
                let at = if *at == usize::MAX { cursor } else { *at };
                let Some(end) = at.checked_add(*remove).filter(|&end| end <= source.len()) else {
                    let mut after = Vec::new();
                    for &bytes in rows {
                        push(&mut after, Row { bytes, context: false })?;
                    }
                    reject(&mut result.rejects, &Hunk { old: at, new: at, before: Vec::new(), after })?;
                    continue;
                };
                source.try_reserve(rows.len().saturating_sub(*remove)).map_err(|_| ENOMEM)?;
                drop(source.splice(at..end, rows.iter().copied()));
                cursor = at + rows.len();
            }
            Ed::Dot { line } => {
                let index = line.unwrap_or(cursor).checked_sub(1).ok_or(EINVAL)?;
                let row = source.get_mut(index).ok_or(EINVAL)?;
                if *row != b"..\n" {
                    return Err(EINVAL);
                }
                *row = b".\n";
                cursor = index + 1;
            }
        }
    }
    for line in source {
        extend(&mut result.content, line)?;
    }
    Ok(result)
}
