use super::{compiler, CompileError, MatchOptions, Matcher, Regex, Syntax};
use core::ops::Range;
use crate::encoding::case::CaseMapping;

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

    pub fn compile_with_classes(
        pattern: &[u8], syntax: Syntax, classes: crate::pattern::ClassLookup,
    ) -> Result<Self, CompileError> {
        Self::compile_with_locale(pattern, syntax, classes, None, false)
    }

    pub fn compile_with_locale(
        pattern: &[u8], syntax: Syntax, classes: crate::pattern::ClassLookup,
        collation: Option<crate::locale_data::collation::CollationRecord<'static>>,
        utf8: bool,
    ) -> Result<Self, CompileError> {
        Self::compile_with_ctype(pattern, syntax, classes, collation,
            if utf8 { CaseMapping::UTF8 } else { CaseMapping::PORTABLE }, utf8)
    }

    /// Compile for the locale and case mode used to execute this pattern.
    pub fn compile_with_ctype(
        pattern: &[u8], syntax: Syntax, classes: crate::pattern::ClassLookup,
        collation: Option<crate::locale_data::collation::CollationRecord<'static>>, case: CaseMapping, ignore_case: bool,
    ) -> Result<Self, CompileError> {
        compiler::compile_with_locale(pattern, syntax, true, classes, collation, case, ignore_case).map(Self)
    }

    pub fn capture_count(&self) -> usize {
        self.0.capture_count()
    }

    pub fn matcher(&self) -> Result<CaptureMatcher<'_>, u32> {
        self.0.matcher().map(CaptureMatcher)
    }
}

pub struct CaptureMatcher<'a>(Matcher<'a>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Preference {
    Unique,
    Longest,
    Pattern,
}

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
        self.find(input, options, output.len(), Preference::Unique, |i, span| output[i] = span)
    }

    /// Find a leftmost-longest match and prefer longer greedy subpatterns in
    /// source order. The output layout is the same as for `find_unique_captures`.
    pub fn find_captures_longest(
        &mut self, input: &[u8], options: MatchOptions, output: &mut [Option<Range<usize>>],
    ) -> Result<bool, CaptureError> {
        self.find(input, options, output.len(), Preference::Longest, |i, span| output[i] = span)
    }

    /// Find a match and report its captures using the pattern's repetition
    /// preferences. The output layout is the same as for `find_unique_captures`.
    pub fn find_captures(
        &mut self, input: &[u8], options: MatchOptions, output: &mut [Option<Range<usize>>],
    ) -> Result<bool, CaptureError> {
        self.find(input, options, output.len(), Preference::Pattern, |i, span| output[i] = span)
    }

    #[cfg(target_arch = "dcpu32")]
    pub(crate) fn find_into(
        &mut self, input: &[u8], options: MatchOptions, slots: usize,
        emit: impl FnMut(usize, Option<Range<usize>>),
    ) -> Result<bool, CaptureError> {
        self.find(input, options, slots, Preference::Pattern, emit)
    }

    fn find(
        &mut self, input: &[u8], options: MatchOptions, slots: usize, preference: Preference,
        mut emit: impl FnMut(usize, Option<Range<usize>>),
    ) -> Result<bool, CaptureError> {
        if slots == 0 {
            return self.0.is_match(input, options).map_err(CaptureError::Resource);
        }
        let Some(mut span) = self.0.find_longest(input, options).map_err(CaptureError::Resource)? else {
            return Ok(false);
        };
        let groups = self.0.regex.groups.min(slots - 1);
        if groups > 0 || (preference == Preference::Pattern && self.0.regex.shortest_limit != 0) {
            span.end = self.0.references.capture(
                self.0.regex, input, options, &span, groups, preference,
            )?;
        }
        emit(0, Some(span));
        for (index, capture) in self.0.references.reported().take(groups).enumerate() {
            emit(index + 1, capture);
        }
        for index in groups + 1..slots {
            emit(index, None);
        }
        Ok(true)
    }
}
