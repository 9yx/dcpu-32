//! A BRE reference uses a capture history particular to each execution path.
use super::{Buffer, Instruction, MatchOptions, Regex};
use core::ops::Range;
use crate::ENOMEM;

pub(super) const CAPTURES: usize = 9;
const UNSET: usize = usize::MAX;
const REQUIRE_PROGRESS: usize = UNSET - 1;
const MAX_BRANCH_STATES: usize = 65_536;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Capture {
    start: usize,
    end: usize,
}

impl Capture {
    const UNMATCHED: Self = Self { start: UNSET, end: UNSET };
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    pc: usize,
    position: usize,
    captures: [Capture; CAPTURES],
}

impl State {
    fn hash(self) -> usize {
        let mut hash = self.pc.wrapping_mul(0x9e37_79b9) ^ self.position;
        for capture in self.captures {
            hash = (hash ^ capture.start).rotate_left(5).wrapping_mul(0x85eb_ca6b);
            hash = (hash ^ capture.end).rotate_left(7).wrapping_mul(0xc2b2_ae35);
        }
        hash ^ (hash >> 16)
    }

    fn reference(&mut self, index: usize, input: &[u8], ignore_case: bool) -> bool {
        let capture = self.captures[index];
        let Some(matched) = input.get(capture.start..capture.end) else { return false; };
        let next = self.position + matched.len();
        let Some(candidate) = input.get(self.position..next) else { return false; };
        let equal = if ignore_case { matched.eq_ignore_ascii_case(candidate) } else { matched == candidate };
        if equal {
            self.position = next;
        }
        equal
    }
}

pub(super) struct Workspace {
    pending: Buffer<State>,
    branches: Buffer<State>,
    slots: Buffer<usize>,
}

impl Workspace {
    pub(super) const fn new() -> Self {
        Self { pending: Buffer::new(), branches: Buffer::new(), slots: Buffer::new() }
    }

    pub(super) fn search(
        &mut self, regex: &Regex, input: &[u8], options: MatchOptions, whole: bool, longest: bool,
    ) -> Result<Option<Range<usize>>, u32> {
        self.pending.truncate(0);
        self.branches.truncate(0);
        self.slots.fill(0);
        for position in 0..=if whole { 0 } else { input.len() } {
            let mut best = None;
            self.pending.extend(&[State { pc: 0, position, captures: [Capture::UNMATCHED; CAPTURES] }])?;
            while let Some(&state) = self.pending.last() {
                self.pending.truncate(self.pending.len() - 1);
                if let Some(end) = self.follow(state, regex, input, options, whole)? {
                    if !longest {
                        return Ok(Some(position..end));
                    }
                    best = Some(best.map_or(end, |previous: usize| previous.max(end)));
                }
            }
            if let Some(end) = best {
                return Ok(Some(position..end));
            }
        }
        Ok(None)
    }

    fn follow(
        &mut self, mut state: State, regex: &Regex, input: &[u8], options: MatchOptions, whole: bool,
    ) -> Result<Option<usize>, u32> {
        loop {
            let instruction = regex.code[state.pc];
            let byte = input.get(state.position).copied();
            match instruction {
                Instruction::Accept => return Ok((!whole || byte.is_none()).then_some(state.position)),
                Instruction::Jump(target) => {
                    state.pc = target;
                    continue;
                }
                Instruction::Split(target) => {
                    // Every loop goes through a split. Merging identical
                    // histories here is sufficient to stop zero-width cycles.
                    if !self.visit_branch(state)? {
                        return Ok(None);
                    }
                    self.pending.extend(&[State { pc: target, ..state }])?;
                }
                Instruction::Start if options.line_start(input, state.position) => {}
                Instruction::End if options.line_end(byte) => {}
                Instruction::CaptureStart { index, clear_to, optional } => {
                    let index = usize::from(index);
                    let repeated = state.captures[index] != Capture::UNMATCHED;
                    state.captures[index + 1..usize::from(clear_to)].fill(Capture::UNMATCHED);
                    state.captures[index] = Capture {
                        start: state.position,
                        end: if optional && repeated { REQUIRE_PROGRESS } else { UNSET },
                    };
                }
                Instruction::CaptureEnd { index, empty_exit } => {
                    let capture = &mut state.captures[usize::from(index)];
                    let empty = capture.start == state.position;
                    if empty && capture.end == REQUIRE_PROGRESS {
                        return Ok(None);
                    }
                    capture.end = state.position;
                    if empty && empty_exit != UNSET {
                        state.pc = empty_exit;
                        continue;
                    }
                }
                Instruction::Reference(index) => {
                    if !state.reference(usize::from(index), input, options.ignore_case) {
                        return Ok(None);
                    }
                }
                instruction if regex.consumes(instruction, byte, options) => state.position += 1,
                _ => return Ok(None),
            }
            state.pc += 1;
        }
    }

    fn visit_branch(&mut self, state: State) -> Result<bool, u32> {
        if !self.slots.is_empty() && self.slots[slot(&self.slots, &self.branches, state)] != 0 {
            return Ok(false);
        }
        if self.branches.len() == MAX_BRANCH_STATES {
            return Err(ENOMEM);
        }
        if (self.branches.len() + 1) * 2 > self.slots.len() {
            let previous = self.slots.len();
            let capacity = previous.max(16) * 2;
            while self.slots.len() < capacity {
                if let Err(error) = self.slots.extend(&[0; 16]) {
                    self.slots.truncate(previous);
                    return Err(error);
                }
            }
            self.slots.fill(0);
            for (index, &entry) in self.branches.iter().enumerate() {
                let at = slot(&self.slots, &self.branches, entry);
                self.slots[at] = index + 1;
            }
        }
        let at = slot(&self.slots, &self.branches, state);
        self.branches.extend(&[state])?;
        self.slots[at] = self.branches.len();
        Ok(true)
    }
}

fn slot(slots: &[usize], branches: &[State], state: State) -> usize {
    let mask = slots.len() - 1;
    let mut at = state.hash() & mask;
    loop {
        let index = slots[at];
        if index == 0 || branches[index - 1] == state {
            return at;
        }
        at = (at + 1) & mask;
    }
}
