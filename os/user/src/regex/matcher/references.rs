//! A BRE reference uses a capture history particular to each execution path.
use super::{captures::Preference, priority, Buffer, CaptureError, Instruction, MatchOptions, Regex};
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
    history: usize,
}

impl State {
    fn new(position: usize) -> Self {
        Self { pc: 0, position, captures: [Capture::UNMATCHED; CAPTURES], history: 0 }
    }

    fn hash(self) -> usize {
        let mut hash = self.pc.wrapping_mul(0x9e37_79b9) ^ self.position ^ self.history.rotate_left(11);
        for capture in self.captures {
            hash = (hash ^ capture.start).rotate_left(5).wrapping_mul(0x85eb_ca6b);
            hash = (hash ^ capture.end).rotate_left(7).wrapping_mul(0xc2b2_ae35);
        }
        hash ^ (hash >> 16)
    }

    fn reference(&mut self, index: usize, input: &[u8], regex: &Regex, ignore_case: bool) -> bool {
        let capture = self.captures[index];
        let Some(matched) = input.get(capture.start..capture.end) else { return false; };
        let candidate = &input[self.position..];
        if ignore_case && regex.case.has_local_case() {
            let mut used = 0;
            let mut matched = matched;
            while !matched.is_empty() {
                let Some((expected, width)) = regex.case.decode(matched) else { return false; };
                let Some((actual, length)) = regex.case.decode(&candidate[used..]) else { return false; };
                if !regex.case.equivalent(expected, actual) { return false; }
                matched = &matched[width..];
                used += length;
            }
            self.position += used;
            return true;
        }
        let Some(candidate) = candidate.get(..matched.len()) else { return false; };
        let equal = if ignore_case { matched.eq_ignore_ascii_case(candidate) } else { matched == candidate };
        if equal {
            self.position += matched.len();
        }
        equal
    }

}

#[derive(Clone, Copy)]
enum Action {
    Open { index: u16, clear_to: u16, rank: u16, start: usize, needs_progress: bool },
    Close { index: u16, end: usize },
    RankStart { rank: u16, start: usize, shortest: bool },
    RankEnd(usize),
}

impl Action {
    fn rank_event(self) -> priority::Event {
        match self {
            Self::Open { rank, start, .. } => priority::Event::Open { rank, start, shortest: false },
            Self::RankStart { rank, start, shortest } => priority::Event::Open { rank, start, shortest },
            Self::Close { end, .. } | Self::RankEnd(end) => priority::Event::Close(end),
        }
    }
}

#[derive(Clone, Copy)]
struct Tag {
    previous: usize,
    action: Action,
}

pub(super) struct Workspace {
    pending: Buffer<State>,
    branches: Buffer<State>,
    slots: Buffer<usize>,
    history: Buffer<Tag>,
    reported: Buffer<Capture>,
    priority: priority::History,
}

impl Workspace {
    pub(super) const fn new() -> Self {
        Self {
            pending: Buffer::new(), branches: Buffer::new(), slots: Buffer::new(),
            history: Buffer::new(), reported: Buffer::new(),
            priority: priority::History::new(),
        }
    }

    fn reset(&mut self) {
        self.pending.truncate(0);
        self.branches.truncate(0);
        self.slots.fill(0);
        self.history.truncate(0);
    }

    pub(super) fn search(
        &mut self, regex: &Regex, input: &[u8], options: MatchOptions, whole: bool, longest: bool,
    ) -> Result<Option<Range<usize>>, u32> {
        self.reset();
        let required_end = whole.then_some(input.len());
        for position in 0..=if whole { 0 } else { input.len() } {
            let mut best = None;
            self.pending.extend(&[State::new(position)])?;
            while let Some(&state) = self.pending.last() {
                self.pending.truncate(self.pending.len() - 1);
                if let Some(state) = self.follow(state, regex, input, options, required_end, false)? {
                    let end = state.position;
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

    pub(super) fn capture(
        &mut self, regex: &Regex, input: &[u8], options: MatchOptions, span: &Range<usize>,
        groups: usize, preference: Preference,
    ) -> Result<usize, CaptureError> {
        self.reset();
        self.reported.truncate(0);
        let ranked = preference != Preference::Unique;
        let shortest_limit = if preference == Preference::Pattern { regex.shortest_limit } else { 0 };
        let required_end = (shortest_limit == 0).then_some(span.end);
        let mut best_end = None;
        self.pending.extend(&[State::new(span.start)]).map_err(CaptureError::Resource)?;
        while let Some(&state) = self.pending.last() {
            self.pending.truncate(self.pending.len() - 1);
            let Some(state) = self.follow(state, regex, input, options, required_end, true)
                .map_err(CaptureError::Resource)? else { continue; };
            let first = best_end.is_none();
            let preferred = if ranked {
                let path = Self::tags(&self.history, state.history).map(Action::rank_event);
                self.priority.consider(first, path, state.position, shortest_limit).map_err(CaptureError::Resource)?
            } else {
                first
            };
            if preferred {
                best_end = Some(state.position);
                self.reported.truncate(0);
                for index in 0..groups {
                    self.reported.extend(&[self.last_capture(state.history, index as u16)])
                        .map_err(CaptureError::Resource)?;
                }
            } else if !ranked && self.reported.iter().enumerate().any(|(index, &capture)| {
                capture != self.last_capture(state.history, index as u16)
            }) {
                return Err(CaptureError::Ambiguous);
            }
        }
        best_end.ok_or(CaptureError::Resource(crate::EIO))
    }

    pub(super) fn reported(&self) -> impl Iterator<Item = Option<Range<usize>>> + '_ {
        self.reported.iter().map(|capture| {
            (*capture != Capture::UNMATCHED).then_some(capture.start..capture.end)
        })
    }

    fn follow(
        &mut self, mut state: State, regex: &Regex, input: &[u8], options: MatchOptions,
        required_end: Option<usize>, record: bool,
    ) -> Result<Option<State>, u32> {
        loop {
            if required_end.is_some_and(|end| state.position > end) {
                return Ok(None);
            }
            let instruction = regex.code[state.pc];
            let byte = input.get(state.position).copied();
            match instruction {
                Instruction::Accept => {
                    return Ok(required_end.is_none_or(|end| state.position == end).then_some(state));
                }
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
                Instruction::CaptureStart { index, clear_to, rank, optional } => {
                    self.open(&mut state, index, clear_to, rank, optional, record)?;
                }
                Instruction::CaptureEnd { index, empty_exit } => {
                    let Some(empty) = self.close(&mut state, index, record)? else { return Ok(None); };
                    if empty && empty_exit != UNSET {
                        state.pc = empty_exit;
                        continue;
                    }
                }
                Instruction::Reference(index) => {
                    if !state.reference(usize::from(index), input, regex, options.ignore_case) {
                        return Ok(None);
                    }
                }
                Instruction::RankStart { rank, shortest } => {
                    if record {
                        let start = state.position;
                        self.record(&mut state, Action::RankStart { rank, start, shortest })?;
                    }
                }
                Instruction::RankEnd => {
                    if record {
                        let end = state.position;
                        self.record(&mut state, Action::RankEnd(end))?;
                    }
                }
                instruction if regex.consumes(instruction, input, state.position, options) => state.position += 1,
                _ => return Ok(None),
            }
            state.pc += 1;
        }
    }

    fn open(
        &mut self, state: &mut State, index: u16, clear_to: u16, rank: u16, optional: bool, record: bool,
    ) -> Result<(), u32> {
        let slot = usize::from(index);
        let needs_progress = if slot < CAPTURES {
            let repeated = state.captures[slot] != Capture::UNMATCHED;
            state.captures[slot + 1..usize::from(clear_to).min(CAPTURES)].fill(Capture::UNMATCHED);
            let needs_progress = optional && repeated;
            state.captures[slot] = Capture { start: state.position, end: if needs_progress { REQUIRE_PROGRESS } else { UNSET } };
            needs_progress
        } else {
            record && optional && self.last_capture(state.history, index) != Capture::UNMATCHED
        };
        if record {
            self.record(state, Action::Open { index, clear_to, rank, start: state.position, needs_progress })?;
        }
        Ok(())
    }

    fn close(&mut self, state: &mut State, index: u16, record: bool) -> Result<Option<bool>, u32> {
        let (start, needs_progress) = if let Some(capture) = state.captures.get_mut(usize::from(index)) {
            let needs_progress = capture.end == REQUIRE_PROGRESS;
            capture.end = state.position;
            (capture.start, needs_progress)
        } else if record {
            self.unfinished(state.history, index)
        } else {
            return Ok(Some(false));
        };
        let empty = start == state.position;
        if empty && needs_progress {
            return Ok(None);
        }
        if record {
            self.record(state, Action::Close { index, end: state.position })?;
        }
        Ok(Some(empty))
    }

    fn record(&mut self, state: &mut State, action: Action) -> Result<(), u32> {
        if self.history.len() == MAX_BRANCH_STATES {
            return Err(ENOMEM);
        }
        self.history.extend(&[Tag { previous: state.history, action }])?;
        state.history = self.history.len();
        Ok(())
    }

    fn tags(history: &[Tag], mut latest: usize) -> impl Iterator<Item = Action> + '_ {
        core::iter::from_fn(move || {
            let tag = history.get(latest.checked_sub(1)?)?;
            latest = tag.previous;
            Some(tag.action)
        })
    }

    fn unfinished(&self, latest: usize, group: u16) -> (usize, bool) {
        Self::tags(&self.history, latest).find_map(|action| match action {
            Action::Open { index, start, needs_progress, .. } if index == group => Some((start, needs_progress)),
            _ => None,
        }).expect("a capture closes only along a path that entered it")
    }

    fn last_capture(&self, latest: usize, group: u16) -> Capture {
        let mut end = None;
        for action in Self::tags(&self.history, latest) {
            match action {
                Action::Close { index, end: offset } if index == group => end = Some(offset),
                Action::Open { index, start, .. } if index == group => {
                    return end.map_or(Capture::UNMATCHED, |end| Capture { start, end });
                }
                Action::Open { index, clear_to, .. } if index < group && group < clear_to => break,
                _ => {}
            }
        }
        Capture::UNMATCHED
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
