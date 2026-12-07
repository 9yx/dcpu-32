//! Function definitions and invocation in the current shell environment.
use super::{diagnostic, is_special_builtin, Error, Flow, Here, Shell, Terminal, Vec, MAX_NESTED_EXECUTION_DEPTH, STORAGE};
use crate::shell::parameters::PositionBuffer;

const MAX_FUNCTIONS: usize = 32;
pub(super) const MAX_FUNCTION_DEPTH: usize = 4;

pub(super) struct FunctionFrame {
    parameters: PositionBuffer,
}

impl FunctionFrame {
    pub(super) const fn new() -> Self {
        Self { parameters: PositionBuffer::new() }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    start: usize,
    body: usize,
    end: usize,
}

pub(super) struct Functions {
    bytes: Vec<u8>,
    entries: [Entry; MAX_FUNCTIONS],
    count: usize,
}

impl Functions {
    pub(super) const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            entries: [Entry { start: 0, body: 0, end: 0 }; MAX_FUNCTIONS],
            count: 0,
        }
    }

    fn index(&self, name: &[u8]) -> Option<usize> {
        self.entries[..self.count].iter().position(|entry| {
            &self.bytes[entry.start..entry.body] == name
        })
    }

    fn body(&self, name: &[u8]) -> Option<&[u8]> {
        let entry = self.entries[self.index(name)?];
        Some(&self.bytes[entry.body..entry.end])
    }

    pub(super) fn remove(&mut self, name: &[u8]) {
        let Some(index) = self.index(name) else { return; };
        let entry = self.entries[index];
        let len = entry.end - entry.start;
        self.bytes.copy_within(entry.end.., entry.start);
        self.bytes.truncate(self.bytes.len() - len);
        self.count -= 1;
        self.entries.copy_within(index + 1..self.count + 1, index);
        for entry in &mut self.entries[index..self.count] {
            entry.start -= len;
            entry.body -= len;
            entry.end -= len;
        }
    }

    fn set(&mut self, name: &[u8], source: &[u8]) -> Result<(), Error> {
        let reclaimed = if let Some(index) = self.index(name) {
            let entry = self.entries[index];
            entry.end - entry.start
        } else if self.count == MAX_FUNCTIONS {
            return Err(Error::Limit);
        } else {
            0
        };
        self.bytes.try_reserve((name.len() + source.len()).saturating_sub(reclaimed))
            .map_err(|_| Error::Limit)?;
        self.remove(name);
        let start = self.bytes.len();
        self.bytes.extend_from_slice(name);
        let body = self.bytes.len();
        self.bytes.extend_from_slice(source);
        self.entries[self.count] = Entry { start, body, end: self.bytes.len() };
        self.count += 1;
        Ok(())
    }
}

pub(super) fn defined(name: &[u8]) -> bool {
    STORAGE.functions.borrow().index(name).is_some()
}

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn define_function(&mut self, name: &[u8], body: &[u8], here: Option<Here<'_>>, interactive: bool) -> Flow {
        let name = match super::syntax::joined_name(name) {
            Ok(name) => name,
            Err(error) => return if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine },
        };
        let name = name.as_ref();
        if is_special_builtin(name) || name == b"trap" {
            diagnostic(b"sh", name, b"special built-in cannot be redefined");
            self.status = 2;
            return if interactive { Flow::NextLine } else { Flow::Exit };
        }
        let result = store_definition(name, body, here);
        if let Err(error) = result {
            return if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine };
        }
        self.status = 0;
        Flow::Continue
    }

    #[inline(never)]
    pub(super) fn invoke_function<'a>(
        &mut self, name: &[u8], args: impl Iterator<Item = &'a [u8]>, terminal: Option<Terminal>, interactive: bool,
    ) -> Flow {
        if usize::from(self.function_depth) >= MAX_FUNCTION_DEPTH || self.execution_depth >= MAX_NESTED_EXECUTION_DEPTH {
            diagnostic(b"sh", name, b"function nesting limit exceeded");
            self.status = 2;
            return Flow::Continue;
        }
        let mut frame = STORAGE.function_frames[usize::from(self.function_depth)].borrow_mut();
        let parameters = &mut frame.parameters;
        let mut source = Vec::new();
        {
            let functions = STORAGE.functions.borrow();
            let body = functions.body(name).expect("resolved function");
            if source.try_reserve_exact(body.len()).is_err() {
                return if self.parse_error(Error::Limit, interactive) { Flow::Exit } else { Flow::NextLine };
            }
            source.extend_from_slice(body);
        }
        if !parameters.load(args) {
            return if self.parse_error(Error::Limit, interactive) { Flow::Exit } else { Flow::NextLine };
        }
        self.parameters.swap_buffer(parameters);
        let original_terminal = core::mem::replace(&mut self.terminal, terminal);
        self.function_depth += 1;
        let result = self.line(&source, interactive, true);
        self.function_depth -= 1;
        self.terminal = original_terminal;
        self.parameters.swap_buffer(parameters);
        *parameters = PositionBuffer::new();
        match result {
            Ok(Flow::Return) => Flow::Continue,
            Ok(flow) => flow,
            Err(error) if self.parse_error(error, interactive) => Flow::Exit,
            Err(_) => Flow::NextLine,
        }
    }
}

fn store_definition(name: &[u8], body: &[u8], here: Option<Here<'_>>) -> Result<(), Error> {
    let mut source = Vec::new();
    source.try_reserve_exact(body.len()).map_err(|_| Error::Limit)?;
    source.extend_from_slice(body);
    if let Some(here) = here {
        here.append_function_documents(body, &mut source)?;
    }
    STORAGE.functions.borrow_mut().set(name, &source)
}
