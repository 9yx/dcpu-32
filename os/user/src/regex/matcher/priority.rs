//! Compare complete subpattern histories at the leftmost matching start.
use super::Buffer;
use core::{cmp::Ordering, mem};

#[derive(Clone, Copy)]
pub(super) enum Event {
    Open { rank: u16, start: usize, shortest: bool },
    Close(usize),
}

#[derive(Clone, Copy)]
struct Node {
    rank: u16,
    start: usize,
    width: usize,
    end: usize,
    shortest: bool,
}

struct Tree {
    nodes: Buffer<Node>,
    totals: Buffer<usize>,
    end: usize,
}

impl Tree {
    const fn new() -> Self {
        Self { nodes: Buffer::new(), totals: Buffer::new(), end: 0 }
    }

    fn read(
        &mut self, reverse: impl Iterator<Item = Event>, end: usize, shortest_limit: usize,
        events: &mut Buffer<Event>, open: &mut Buffer<usize>,
    ) -> Result<(), u32> {
        self.nodes.truncate(0);
        self.end = end;
        self.totals.truncate(shortest_limit);
        self.totals.fill(0);
        while self.totals.len() < shortest_limit {
            let block = [0; 32];
            self.totals.extend(&block[..(shortest_limit - self.totals.len()).min(block.len())])?;
        }
        events.truncate(0);
        open.truncate(0);
        for event in reverse {
            events.extend(&[event])?;
        }
        for &event in events.iter().rev() {
            match event {
                Event::Open { rank, start, shortest } => {
                    open.extend(&[self.nodes.len()])?;
                    self.nodes.extend(&[Node { rank, start, width: 0, end: 0, shortest }])?;
                }
                Event::Close(end) => {
                    let at = *open.last().ok_or(crate::EIO)?;
                    open.truncate(open.len() - 1);
                    let next = self.nodes.len();
                    let node = &mut self.nodes[at];
                    node.width = end - node.start;
                    node.end = next;
                    if node.shortest && shortest_limit != 0 {
                        self.totals[usize::from(node.rank)] += node.width;
                    }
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
    shortest_iterations: bool,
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

    pub(super) fn consider(
        &mut self, first: bool, path: impl Iterator<Item = Event>, end: usize, shortest_limit: usize,
    ) -> Result<bool, u32> {
        self.candidate.read(path, end, shortest_limit, &mut self.events, &mut self.open)?;
        // Each shortest repetition contributes its input width across its
        // occurrences, ordered by syntactic position. Unvisited sites add zero.
        let preference = if first { Ordering::Greater } else {
            self.best.totals.iter().cmp(self.candidate.totals.iter())
                .then(self.candidate.end.cmp(&self.best.end))
        };
        let preferred = if preference.is_eq() {
            compare(&self.candidate.nodes, &self.best.nodes, &mut self.levels, shortest_limit != 0)?.is_gt()
        } else {
            preference.is_gt()
        };
        if preferred {
            mem::swap(&mut self.best, &mut self.candidate);
        }
        Ok(preferred)
    }
}

fn compare(
    left: &[Node], right: &[Node], levels: &mut Buffer<Level>, honor_shortest: bool,
) -> Result<Ordering, u32> {
    levels.truncate(0);
    levels.extend(&[Level {
        left: 0, right: 0, left_end: left.len(), right_end: right.len(), shortest_iterations: false,
    }])?;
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
        let width = if honor_shortest && (a.shortest || level.shortest_iterations) {
            b.width.cmp(&a.width)
        } else {
            a.width.cmp(&b.width)
        };
        let preference = b.rank.cmp(&a.rank).then(width).then(b.start.cmp(&a.start));
        if !preference.is_eq() {
            return Ok(preference);
        }
        // Compare children before moving to the next sibling. For a repeat,
        // the children represent successive iterations in input order.
        *levels.last_mut().unwrap() = Level { left: a.end, right: b.end, ..level };
        if level.left + 1 < a.end || level.right + 1 < b.end {
            levels.extend(&[Level {
                left: level.left + 1, right: level.right + 1, left_end: a.end, right_end: b.end,
                shortest_iterations: a.shortest,
            }])?;
        }
    }
    Ok(Ordering::Equal)
}
