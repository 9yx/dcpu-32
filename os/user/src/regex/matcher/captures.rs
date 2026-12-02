use super::{compiler, CompileError, MatchOptions, Matcher, Regex, Syntax};
use core::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureError {
    Ambiguous,
    Resource(u32),
}

pub struct CaptureRegex(Regex);

impl CaptureRegex {
    /// Compile with instructions that retain the boundaries of every group.
    pub fn compile(pattern: &[u8], syntax: Syntax) -> Result<Self, CompileError> {
        compiler::compile(pattern, syntax, true).map(Self)
    }

    pub fn capture_count(&self) -> usize {
        self.0.capture_count()
    }

    pub fn matcher(&self) -> Result<CaptureMatcher<'_>, u32> {
        self.0.matcher().map(CaptureMatcher)
    }
}

pub struct CaptureMatcher<'a>(Matcher<'a>);

impl CaptureMatcher<'_> {
    /// Find a leftmost-longest match and report group boundaries when the
    /// paths to that span agree on the requested groups.
    ///
    /// Output index zero is the whole span. The following entries are capture
    /// groups in source order. `None` denotes a non-participating group or a
    /// slot beyond the group count. Output is written only on success.
    pub fn find_unique_captures(
        &mut self, input: &[u8], options: MatchOptions, output: &mut [Option<Range<usize>>],
    ) -> Result<bool, CaptureError> {
        self.find(input, options, output, false)
    }

    /// Find a leftmost-longest match and prefer longer greedy subpatterns in
    /// source order. The output layout is the same as for `find_unique_captures`.
    pub fn find_captures_longest(
        &mut self, input: &[u8], options: MatchOptions, output: &mut [Option<Range<usize>>],
    ) -> Result<bool, CaptureError> {
        self.find(input, options, output, true)
    }

    fn find(
        &mut self, input: &[u8], options: MatchOptions, output: &mut [Option<Range<usize>>], ranked: bool,
    ) -> Result<bool, CaptureError> {
        let Some(span) = self.0.find_longest(input, options).map_err(CaptureError::Resource)? else {
            return Ok(false);
        };
        let groups = self.0.regex.groups.min(output.len().saturating_sub(1));
        if groups > 0 {
            self.0.references.capture(self.0.regex, input, options, &span, &mut output[1..=groups], ranked)?;
        }
        if let Some(first) = output.first_mut() {
            *first = Some(span);
            output[groups + 1..].fill(None);
        }
        Ok(true)
    }
}
