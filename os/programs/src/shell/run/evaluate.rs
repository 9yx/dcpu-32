//! Validate and execute the text constructed by the eval special built-in.
use super::{CommandInput, Error, Flow, InputPass, Shell, MAX_LINE, MAX_NESTED_EXECUTION_DEPTH};

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn eval<'a>(&mut self, args: impl Iterator<Item = &'a [u8]>, interactive: bool, fatal: bool) -> Flow {
        let mut source = [0; MAX_LINE];
        let Some(len) = concatenate(args, &mut source) else {
            return self.eval_limit(!fatal);
        };
        if source[..len].iter().all(|&byte| byte == b' ') {
            self.status = 0;
            return Flow::Continue;
        }
        if self.execution_depth >= MAX_NESTED_EXECUTION_DEPTH {
            return self.eval_limit(!fatal);
        }

        let input = |echo_input| CommandInput::Bytes { bytes: source[..len].iter(), echo_input };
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

    fn eval_limit(&mut self, interactive: bool) -> Flow {
        if self.parse_error(Error::Limit, interactive) { Flow::Exit } else { Flow::Continue }
    }
}

fn concatenate<'a>(args: impl Iterator<Item = &'a [u8]>, output: &mut [u8]) -> Option<usize> {
    let mut used = 0;
    for (index, arg) in args.enumerate() {
        if index != 0 {
            *output.get_mut(used)? = b' ';
            used += 1;
        }
        let end = used + arg.len();
        output.get_mut(used..end)?.copy_from_slice(arg);
        used = end;
    }
    Some(used)
}
