//! Function definitions and invocation in the current shell environment.
use super::{diagnostic, is_special_builtin, Error, Flow, Here, Shell, Terminal, MAX_LINE, MAX_NESTED_EXECUTION_DEPTH, STORAGE};
use crate::shell::parameters::PositionBuffer;

const MAX_FUNCTIONS: usize = 32;
const STORE_BYTES: usize = 8192;
pub(super) const MAX_FUNCTION_DEPTH: usize = 4;

pub(super) struct FunctionFrame {
    source: [u8; MAX_LINE],
    parameters: PositionBuffer,
}

impl FunctionFrame {
    pub(super) const fn new() -> Self {
        Self { source: [0; MAX_LINE], parameters: PositionBuffer::new() }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    start: u16,
    body: u16,
    end: u16,
}

pub(super) struct Functions {
    bytes: [u8; STORE_BYTES],
    entries: [Entry; MAX_FUNCTIONS],
    count: usize,
    used: usize,
}

impl Functions {
    pub(super) const fn new() -> Self {
        Self {
            bytes: [0; STORE_BYTES],
            entries: [Entry { start: 0, body: 0, end: 0 }; MAX_FUNCTIONS],
            count: 0,
            used: 0,
        }
    }

    fn index(&self, name: &[u8]) -> Option<usize> {
        self.entries[..self.count].iter().position(|entry| {
            &self.bytes[usize::from(entry.start)..usize::from(entry.body)] == name
        })
    }

    fn body(&self, name: &[u8]) -> Option<&[u8]> {
        let entry = self.entries[self.index(name)?];
        Some(&self.bytes[usize::from(entry.body)..usize::from(entry.end)])
    }

    pub(super) fn remove(&mut self, name: &[u8]) {
        let Some(index) = self.index(name) else { return; };
        let entry = self.entries[index];
        let len = entry.end - entry.start;
        self.bytes.copy_within(usize::from(entry.end)..self.used, usize::from(entry.start));
        self.used -= usize::from(len);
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
            usize::from(entry.end - entry.start)
        } else if self.count == MAX_FUNCTIONS {
            return Err(Error::Limit);
        } else {
            0
        };
        if self.used - reclaimed + name.len() + source.len() > self.bytes.len() {
            return Err(Error::Limit);
        }
        self.remove(name);
        let body = self.used + name.len();
        let end = body + source.len();
        self.bytes[self.used..body].copy_from_slice(name);
        self.bytes[body..end].copy_from_slice(source);
        self.entries[self.count] = Entry { start: self.used as u16, body: body as u16, end: end as u16 };
        self.count += 1;
        self.used = end;
        Ok(())
    }
}

pub(super) fn defined(name: &[u8]) -> bool {
    STORAGE.functions.borrow().index(name).is_some()
}

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn define_function(&mut self, name: &[u8], body: &[u8], here: Option<Here<'_>>, interactive: bool) -> Flow {
        if is_special_builtin(name) || matches!(name, b"eval" | b"exec" | b"readonly" | b"times" | b"trap") {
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
        let FunctionFrame { source, parameters } = &mut *frame;
        let len = {
            let functions = STORAGE.functions.borrow();
            let body = functions.body(name).expect("resolved function");
            source[..body.len()].copy_from_slice(body);
            body.len()
        };
        if !parameters.load(args) {
            return if self.parse_error(Error::Limit, interactive) { Flow::Exit } else { Flow::NextLine };
        }
        self.parameters.swap_buffer(parameters);
        let original_terminal = core::mem::replace(&mut self.terminal, terminal);
        self.function_depth += 1;
        let result = self.line(&source[..len], interactive);
        self.function_depth -= 1;
        self.terminal = original_terminal;
        self.parameters.swap_buffer(parameters);
        match result {
            Ok(Flow::Return) => Flow::Continue,
            Ok(flow) => flow,
            Err(error) if self.parse_error(error, interactive) => Flow::Exit,
            Err(_) => Flow::NextLine,
        }
    }
}

fn store_definition(name: &[u8], body: &[u8], here: Option<Here<'_>>) -> Result<(), Error> {
    let mut source = [0; MAX_LINE];
    source[..body.len()].copy_from_slice(body);
    let extra = here.map_or(Ok(0), |here| here.append_function_documents(body, &mut source[body.len()..]))?;
    STORAGE.functions.borrow_mut().set(name, &source[..body.len() + extra])
}
