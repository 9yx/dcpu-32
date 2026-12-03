//! Produce a shortest insertion/deletion script with bidirectional Myers search.
use alloc::vec::Vec;
use core::ops::Range;
use dcpu32_user::{ENOMEM, EOVERFLOW};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Change {
    pub(super) before: Range<usize>,
    pub(super) after: Range<usize>,
}

pub(super) fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), u32> {
    values.try_reserve(1).map_err(|_| ENOMEM)?;
    values.push(value);
    Ok(())
}

pub(super) fn between(
    before: usize, after: usize, equal: impl Fn(usize, usize) -> bool,
) -> Result<Vec<Change>, u32> {
    let mut changes: Vec<Change> = Vec::new();
    let mut pending = Vec::new();
    let mut search = Search::default();
    push(&mut pending, Change { before: 0..before, after: 0..after })?;
    while let Some(mut region) = pending.pop() {
        let Change { before, after } = &mut region;
        while before.start < before.end && after.start < after.end && equal(before.start, after.start) {
            before.start += 1;
            after.start += 1;
        }
        while before.start < before.end && after.start < after.end && equal(before.end - 1, after.end - 1) {
            before.end -= 1;
            after.end -= 1;
        }
        if before.start == before.end && after.start == after.end {
            continue;
        }
        if before.start < before.end && after.start < after.end {
            let count = (before.len(), after.len());
            if let Some((x, y)) = search.middle(count, |x, y| equal(before.start + x, after.start + y))?
                .filter(|&point| point != (0, 0) && point != count)
            {
                let x = before.start + x;
                let y = after.start + y;
                push(&mut pending, Change { before: x..before.end, after: y..after.end })?;
                push(&mut pending, Change { before: before.start..x, after: after.start..y })?;
                continue;
            }
        }
        if let Some(previous) = changes.last_mut().filter(|previous| {
            previous.before.end == before.start && previous.after.end == after.start
        }) {
            previous.before.end = before.end;
            previous.after.end = after.end;
        } else {
            push(&mut changes, region)?;
        }
    }
    Ok(changes)
}

#[derive(Default)]
struct Search {
    forward: Vec<isize>,
    reverse: Vec<isize>,
}

impl Search {
    fn middle(
        &mut self, (width, height): (usize, usize), equal: impl Fn(usize, usize) -> bool,
    ) -> Result<Option<(usize, usize)>, u32> {
        let combined = width.checked_add(height).ok_or(EOVERFLOW)?;
        let limit = combined.div_ceil(2);
        let capacity = limit.checked_mul(2).and_then(|n| n.checked_add(3)).ok_or(EOVERFLOW)?;
        let offset = isize::try_from(limit + 1).map_err(|_| EOVERFLOW)?;
        let width = isize::try_from(width).map_err(|_| EOVERFLOW)?;
        let height = isize::try_from(height).map_err(|_| EOVERFLOW)?;
        let delta = width - height;
        let odd = delta % 2 != 0;
        for wave in [&mut self.forward, &mut self.reverse] {
            wave.clear();
            wave.try_reserve_exact(capacity).map_err(|_| ENOMEM)?;
            wave.resize(capacity, -1);
            wave[(offset + 1) as usize] = 0;
        }

        for distance in 0..=limit as isize {
            for k in (-distance..=distance).step_by(2) {
                let x = advance(&mut self.forward, offset, k, distance, width, height, &equal);
                let opposite = delta - k;
                if odd && x >= 0 && opposite.abs() < distance {
                    let reverse = self.reverse[(offset + opposite) as usize];
                    if reverse >= 0 && x >= width - reverse {
                        return Ok(Some((x as usize, (x - k) as usize)));
                    }
                }
            }
            for k in (-distance..=distance).step_by(2) {
                let x = advance(&mut self.reverse, offset, k, distance, width, height, |x, y| {
                    equal(width as usize - 1 - x, height as usize - 1 - y)
                });
                let opposite = delta - k;
                if !odd && x >= 0 && opposite.abs() <= distance {
                    let forward = self.forward[(offset + opposite) as usize];
                    if forward >= 0 && forward >= width - x {
                        return Ok(Some((forward as usize, (forward - opposite) as usize)));
                    }
                }
            }
        }
        Ok(None)
    }
}

fn advance(
    wave: &mut [isize], offset: isize, diagonal: isize, distance: isize,
    width: isize, height: isize, equal: impl Fn(usize, usize) -> bool,
) -> isize {
    let at = (offset + diagonal) as usize;
    let down = if diagonal == distance && distance != 0 { -1 } else { wave[at + 1] };
    let across = if diagonal == -distance || wave[at - 1] == -1 { -1 } else { wave[at - 1] + 1 };
    let mut x = down.max(across);
    let mut y = x - diagonal;
    if x < 0 || y < 0 || x > width || y > height {
        wave[at] = -1;
        return -1;
    }
    while x < width && y < height && equal(x as usize, y as usize) {
        x += 1;
        y += 1;
    }
    wave[at] = x;
    x
}
