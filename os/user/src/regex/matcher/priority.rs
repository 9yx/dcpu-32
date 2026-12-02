//! Compare complete histories of greedy subpatterns within one whole span.
use super::Buffer;
use core::{cmp::Ordering, mem};

#[derive(Clone, Copy)]
pub(super) enum Event {
    Open { rank: u16, start: usize },
    Close(usize),
}

#[derive(Clone, Copy)]
struct Node {
    rank: u16,
    start: usize,
    width: usize,
    end: usize,
}

struct Tree {
    nodes: Buffer<Node>,
}

impl Tree {
    const fn new() -> Self {
        Self { nodes: Buffer::new() }
    }

    fn read(
        &mut self, reverse: impl Iterator<Item = Event>,
        events: &mut Buffer<Event>, open: &mut Buffer<usize>,
    ) -> Result<(), u32> {
        self.nodes.truncate(0);
        events.truncate(0);
        open.truncate(0);
        for event in reverse {
            events.extend(&[event])?;
        }
        for &event in events.iter().rev() {
            match event {
                Event::Open { rank, start } => {
                    open.extend(&[self.nodes.len()])?;
                    self.nodes.extend(&[Node { rank, start, width: 0, end: 0 }])?;
                }
                Event::Close(end) => {
                    let at = *open.last().ok_or(crate::EIO)?;
                    open.truncate(open.len() - 1);
                    let next = self.nodes.len();
                    let node = &mut self.nodes[at];
                    node.width = end - node.start;
                    node.end = next;
                }
            }
        }
        if !open.is_empty() {
            return Err(crate::EIO);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Level {
    left: usize,
    right: usize,
    left_end: usize,
    right_end: usize,
}

pub(super) struct History {
    best: Tree,
    candidate: Tree,
    events: Buffer<Event>,
    open: Buffer<usize>,
    levels: Buffer<Level>,
}

impl History {
    pub(super) const fn new() -> Self {
        Self {
            best: Tree::new(), candidate: Tree::new(), events: Buffer::new(),
            open: Buffer::new(), levels: Buffer::new(),
        }
    }

    pub(super) fn consider(&mut self, first: bool, path: impl Iterator<Item = Event>) -> Result<bool, u32> {
        self.candidate.read(path, &mut self.events, &mut self.open)?;
        let preferred = first || compare(&self.candidate.nodes, &self.best.nodes, &mut self.levels)?.is_gt();
        if preferred {
            mem::swap(&mut self.best, &mut self.candidate);
        }
        Ok(preferred)
    }
}

fn compare(left: &[Node], right: &[Node], levels: &mut Buffer<Level>) -> Result<Ordering, u32> {
    levels.truncate(0);
    levels.extend(&[Level { left: 0, right: 0, left_end: left.len(), right_end: right.len() }])?;
    while let Some(&level) = levels.last() {
        let have_left = level.left < level.left_end;
        let have_right = level.right < level.right_end;
        if have_left != have_right {
            return Ok(have_left.cmp(&have_right));
        }
        if !have_left {
            levels.truncate(levels.len() - 1);
            continue;
        }
        let a = left[level.left];
        let b = right[level.right];
        let preference = b.rank.cmp(&a.rank).then(a.width.cmp(&b.width)).then(b.start.cmp(&a.start));
        if !preference.is_eq() {
            return Ok(preference);
        }
        // Compare children before moving to the next sibling. For a repeat,
        // the children represent successive iterations in input order.
        *levels.last_mut().unwrap() = Level { left: a.end, right: b.end, ..level };
        if level.left + 1 < a.end || level.right + 1 < b.end {
            levels.extend(&[Level {
                left: level.left + 1, right: level.right + 1, left_end: a.end, right_end: b.end,
            }])?;
        }
    }
    Ok(Ordering::Equal)
}
