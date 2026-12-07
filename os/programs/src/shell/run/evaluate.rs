//! Validate and execute the text constructed by the eval special built-in.
use super::{CommandInput, Error, Flow, InputPass, Shell, Vec, MAX_NESTED_EXECUTION_DEPTH};

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn eval<'a>(&mut self, args: impl Iterator<Item = &'a [u8]>, interactive: bool, fatal: bool) -> Flow {
        let Some(source) = concatenate(args) else {
            return self.eval_limit(!fatal);
        };
        self.eval_source(&source, interactive, fatal)
    }

    pub(super) fn eval_source(&mut self, source: &[u8], interactive: bool, fatal: bool) -> Flow {
        if source.iter().all(|&byte| byte == b' ') {
            self.status = 0;
            return Flow::Continue;
        }
        if self.execution_depth >= MAX_NESTED_EXECUTION_DEPTH {
            return self.eval_limit(!fatal);
        }

        let input = |echo_input| CommandInput::Bytes { bytes: source.iter(), echo_input, aliases_expanded: false };
        match self.read_input(input(false), false, interactive, InputPass::Validate) {
            Flow::Continue | Flow::Empty => (),
            Flow::Exit if !fatal => return Flow::Continue,
            flow => return flow,
        }

        let previous = core::mem::replace(&mut self.evaluating, true);
        self.execution_depth += 1;
        let flow = self.read_commands(input(true), false, interactive);
        self.execution_depth -= 1;
        self.evaluating = previous;
        if flow == Flow::Empty {
            self.status = 0;
            Flow::Continue
        } else {
            flow
        }
    }

    pub(super) fn eval_limit(&mut self, interactive: bool) -> Flow {
        if self.parse_error(Error::Limit, interactive) { Flow::Exit } else { Flow::Continue }
    }
}

fn concatenate<'a>(args: impl Iterator<Item = &'a [u8]>) -> Option<Vec<u8>> {
    let mut source = Vec::new();
    for (index, arg) in args.enumerate() {
        let separator = index != 0;
        source.try_reserve(arg.len().checked_add(usize::from(separator))?).ok()?;
        if separator {
            source.push(b' ');
        }
        source.extend_from_slice(arg);
    }
    Some(source)
}
