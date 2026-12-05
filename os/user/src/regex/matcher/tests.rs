use super::{CaptureError, CaptureRegex, CompileError, MatchOptions, Regex, Syntax};

const ERE: Syntax = Syntax::Extended { minimal: false };

fn matches(pattern: &[u8], syntax: Syntax, input: &[u8]) -> bool {
    Regex::compile(pattern, syntax).unwrap().matcher().unwrap()
        .is_match(input, MatchOptions::default()).unwrap()
}

#[test]
fn alternatives_and_repeated_groups_relocate_their_outgoing_edges() {
    for (pattern, yes, no) in [
        (b"^a(b|cd){2,3}e$".as_slice(), b"abcdbe".as_slice(), b"abbe!".as_slice()),
        (b"^((x|yz){0,2}w){2,}z$", b"xyzwxwz", b"xxwwx"),
        (b"^(x|y){0}z$", b"z", b"xz"),
        (b"^(ab){3,}c$", b"ababababc", b"ababc"),
        (b"^x((a|b)*)*y$", b"xabababy", b"xxabababy"),
        (b"(^a|z$)", b"xz", b"xzx"),
        (b"^()a$", b"a", b"aa"),
    ] {
        assert!(matches(pattern, ERE, yes), "{pattern:?} on {yes:?}");
        assert!(!matches(pattern, ERE, no), "{pattern:?} on {no:?}");
    }
    assert!(matches(br"^\(ab\)\{2,3\}$", Syntax::Basic, b"ababab"));
    assert!(!matches(br"^\(ab\)\{2,3\}$", Syntax::Basic, b"abababab"));
}

#[test]
fn start_end_newline_and_case_options_survive_matcher_reuse() {
    let regex = Regex::compile(b"^[^0-9][a-z]+.$", ERE).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let flags = MatchOptions {
        ignore_case: true,
        newline_sensitive: true,
        not_beginning_of_line: true,
        not_end_of_line: true,
    };
    assert!(matcher.is_match(b"9\nXyZ\n0", flags).unwrap());
    assert!(!matcher.is_match(b"XyZ", flags).unwrap());
    assert!(!matcher.is_match(b"Xy\nZ", flags).unwrap());
    assert!(!matcher.is_match(b"\n9Aa!\n", flags).unwrap());
    assert!(matcher.is_match(b"Xy\n", MatchOptions::default()).unwrap());

    let regex = Regex::compile(b"^\n$", ERE).unwrap();
    assert!(regex.matcher().unwrap().is_match(b"\n", MatchOptions::default()).unwrap());
    assert!(matches(b"\xff", ERE, b"a\xffb"));
    assert!(!matches(b".", ERE, b"\0"));
}

#[test]
fn empty_matches_and_ambiguous_loops_are_bounded_by_input_positions() {
    assert!(matches(b"", ERE, b""));
    assert!(matches(b"^a*$", ERE, b""));
    assert!(matches(b"(a*)*", ERE, b"bbb"));
    assert!(!matches(b"^(a|aa)*b$", ERE, &[b'a'; 32_768]));
    assert!(matches(b"(a|aa)*b", ERE, b"zzaaaaab"));
}

#[test]
fn whole_input_requires_one_path_to_cover_both_boundaries() {
    let regex = Regex::compile(b"(a|abc|z)", ERE).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let options = MatchOptions::default();
    assert!(matcher.is_full_match(b"abc", options).unwrap());
    assert!(matcher.is_full_match(b"a", options).unwrap());
    assert!(!matcher.is_full_match(b"za", options).unwrap());
    assert!(!matcher.is_full_match(b"xyz", options).unwrap());
    assert!(matcher.is_match(b"xyz", options).unwrap());
    let regex = Regex::compile(b"a*", ERE).unwrap();
    assert!(regex.matcher().unwrap().is_full_match(b"", options).unwrap());
}

#[test]
fn invalid_patterns_and_large_expansion_have_explicit_errors() {
    assert!(matches!(Regex::compile(b"((a{255}){255}){255}", ERE), Err(CompileError::Space)));
    assert!(matches!(Regex::compile(b"a[", ERE), Err(CompileError::Syntax(_))));
}

#[test]
fn basic_references_use_the_latest_participating_capture() {
    for (pattern, yes, no) in [
        (br"^\(.*\)\1$".as_slice(), b"abcdabcd".as_slice(), b"abcdabc!".as_slice()),
        (br"^\(a\)*\1$", b"aa", b"a"),
        (br"^\(a\(b\)*\)*\2$", b"ababb", b"abab"),
        (br"^\(ab*\)*\1$", b"ababbabb", b"ababbab"),
        (br"^\(a*\)*\1$", b"", b"a"),
        (br"^\(a*\)\{0,3\}\1$", b"aaaa", b"a"),
        (br"^\(a*\)\{2,\}\1$", b"a", b"b"),
        (br"^\(a\)\1\{2,3\}$", b"aaaa", b"aa"),
        (br"^\(\(a\)\2\)\1$", b"aaaa", b"aaa"),
        (br"^\(\(a*\)*\)*\2$", b"", b"b"),
    ] {
        assert!(matches(pattern, Syntax::Basic, yes), "{pattern:?} on {yes:?}");
        assert!(!matches(pattern, Syntax::Basic, no), "{pattern:?} on {no:?}");
    }
}

#[test]
fn reference_matchers_reuse_scratch_and_anchor_the_entire_input() {
    let regex = Regex::compile(br"\([a-z]\{2\}\)\1", Syntax::Basic).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let sensitive = MatchOptions::default();
    let insensitive = MatchOptions { ignore_case: true, ..sensitive };
    assert!(matcher.is_match(b"x-abAB-y", insensitive).unwrap());
    assert!(!matcher.is_full_match(b"x-abAB-y", insensitive).unwrap());
    assert!(!matcher.is_full_match(b"abAB", sensitive).unwrap());
    assert!(matcher.is_full_match(b"abAB", insensitive).unwrap());
    assert!(matcher.is_full_match(b"abab", sensitive).unwrap());
}

#[test]
fn matchers_can_be_reused_after_exhausting_reference_workspace() {
    let regex = Regex::compile(br"\(a*\)\1b", Syntax::Basic).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let options = MatchOptions::default();
    assert_eq!(matcher.is_match(&[b'a'; 1024], options), Err(crate::ENOMEM));
    assert_eq!(matcher.is_full_match(b"aab", options), Ok(true));
    assert_eq!(matcher.is_full_match(b"ab", options), Ok(false));
}

#[test]
fn span_search_prefers_earlier_starts_even_when_they_accept_later() {
    let options = MatchOptions::default();
    for (pattern, input, expected) in [
        (b"ab.*z|bc".as_slice(), b"abcxyz".as_slice(), Some(0..6)),
        (b"ab.*q|bc", b"abcxyz", Some(1..3)),
        (b"(b|bb)", b"abbb", Some(1..3)),
        (b"a*|z", b"zaaa", Some(0..1)),
        (b"b*", b"abbb", Some(0..0)),
        (b"a+", b"", None),
        (b"a*", b"", Some(0..0)),
        (b"[^x]+", b"x\xff\xffx", Some(1..3)),
    ] {
        let regex = Regex::compile(pattern, ERE).unwrap();
        let mut matcher = regex.matcher().unwrap();
        assert_eq!(matcher.find_longest(input, options), Ok(expected.clone()), "{pattern:?}");
        assert_eq!(matcher.is_match(input, options), Ok(expected.is_some()));
        assert_eq!(matcher.find_longest(input, options), Ok(expected));
    }
}

#[test]
fn span_offsets_use_input_bytes_with_newline_anchors_and_basic_references() {
    let regex = Regex::compile(b"^[a-z]+$", ERE).unwrap();
    let options = MatchOptions {
        ignore_case: true, newline_sensitive: true,
        not_beginning_of_line: true, not_end_of_line: true,
    };
    assert_eq!(
        regex.matcher().unwrap().find_longest(b"X\nMiX\nlast", options),
        Ok(Some(2..5)),
    );
    let regex = Regex::compile(br"\(a*\)\1b", Syntax::Basic).unwrap();
    let mut matcher = regex.matcher().unwrap();
    assert_eq!(matcher.find_longest(b"#aaaaab#aaaab", MatchOptions::default()), Ok(Some(2..7)));
    assert_eq!(matcher.find_longest(b"a", MatchOptions::default()), Ok(None));
}

#[test]
fn capture_replay_distinguishes_empty_unmatched_and_trailing_slots() {
    let regex = CaptureRegex::compile(b"^((x)|(y))()$", ERE).unwrap();
    assert_eq!(regex.capture_count(), 4);
    let mut matcher = regex.matcher().unwrap();
    let mut slots = [Some(99..100), None, None, None, None, Some(99..100)];
    assert_eq!(matcher.find_unique_captures(b"x", MatchOptions::default(), &mut slots), Ok(true));
    assert_eq!(slots, [Some(0..1), Some(0..1), Some(0..1), None, Some(1..1), None]);
    let previous = slots.clone();
    assert_eq!(matcher.find_unique_captures(b"z", MatchOptions::default(), &mut slots), Ok(false));
    assert_eq!(slots, previous);
}

#[test]
fn capture_replay_returns_last_iteration_and_clears_its_unmatched_children() {
    let regex = CaptureRegex::compile(b"^(a(b)?){2}$", ERE).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let mut slots = [None, None, None];
    assert_eq!(matcher.find_unique_captures(b"aba", MatchOptions::default(), &mut slots), Ok(true));
    assert_eq!(slots, [Some(0..3), Some(2..3), None]);
    let regex = CaptureRegex::compile(br"^\(ab\)\1\(c\)$", Syntax::Basic).unwrap();
    let mut matcher = regex.matcher().unwrap();
    assert_eq!(matcher.find_unique_captures(b"ababc", MatchOptions::default(), &mut slots), Ok(true));
    assert_eq!(slots, [Some(0..5), Some(0..2), Some(4..5)]);
}

#[test]
fn capture_replay_tracks_groups_beyond_bre_backreference_numbers() {
    let regex = CaptureRegex::compile(b"^(a)(b)(c)(d)(e)(f)(g)(h)(i)(j+)(k)$", ERE).unwrap();
    assert_eq!(regex.capture_count(), 11);
    let mut slots = core::array::from_fn::<_, 12, _>(|_| None);
    assert_eq!(regex.matcher().unwrap().find_unique_captures(
        b"abcdefghijjk", MatchOptions::default(), &mut slots,
    ), Ok(true));
    assert_eq!(slots[0], Some(0..12));
    for (index, span) in slots[1..=9].iter().enumerate() {
        assert_eq!(*span, Some(index..index + 1));
    }
    assert_eq!(slots[10..], [Some(9..11), Some(11..12)]);
}

#[test]
fn capture_replay_reports_ambiguity_without_writing_tentative_offsets() {
    let regex = CaptureRegex::compile(b"(a|aa)(a?)", ERE).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let options = MatchOptions::default();
    let mut slots = [Some(77..78), Some(77..78), None];
    assert_eq!(matcher.find_unique_captures(b"aa", options, &mut slots), Err(CaptureError::Ambiguous));
    assert_eq!(slots, [Some(77..78), Some(77..78), None]);
    assert_eq!(matcher.find_unique_captures(b"aa", options, &mut slots[..1]), Ok(true));
    assert_eq!(slots[0], Some(0..2));
}

#[test]
fn greedy_capture_selection_ranks_subpatterns_in_source_order() {
    let options = MatchOptions::default();
    for (pattern, input, expected) in [
        (b".*(.*)".as_slice(), b"abcdef".as_slice(), [Some(0..6), Some(6..6), None]),
        (b"(.*).*", b"abcdef", [Some(0..6), Some(0..6), None]),
        (b"(a|aa)(a?)", b"aa", [Some(0..2), Some(0..2), Some(2..2)]),
        (b"(a*)*", b"bc", [Some(0..0), Some(0..0), None]),
        (b"^(a|aa)*(b)$", b"aaab", [Some(0..4), Some(2..3), Some(3..4)]),
        (b"^(a+)(a*)$", b"aaa", [Some(0..3), Some(0..3), Some(3..3)]),
        (b"ab|(a)b", b"ab", [Some(0..2), None, None]),
    ] {
        let compiled = CaptureRegex::compile(pattern, ERE).unwrap();
        let mut matcher = compiled.matcher().unwrap();
        let mut slots = [None, None, None];
        assert_eq!(matcher.find_captures_longest(input, options, &mut slots), Ok(true), "{pattern:?}");
        assert_eq!(slots, expected, "{pattern:?}");
    }
}

#[test]
fn greedy_selection_retains_all_iteration_lengths_before_reporting_the_last() {
    let regex = CaptureRegex::compile(b"^((a|aa){1,2}b)+$", ERE).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let mut spans = [None, None, None];
    assert_eq!(matcher.find_captures_longest(b"aabaaab", MatchOptions::default(), &mut spans), Ok(true));
    assert_eq!(spans, [Some(0..7), Some(3..7), Some(5..6)]);

    let regex = CaptureRegex::compile(br"^\(ab*\)*\1$", Syntax::Basic).unwrap();
    let mut matcher = regex.matcher().unwrap();
    assert_eq!(matcher.find_captures_longest(b"ababbabb", MatchOptions::default(), &mut spans), Ok(true));
    assert_eq!(spans, [Some(0..8), Some(2..5), None]);
}

#[test]
fn shortest_repetitions_affect_whole_spans_and_nested_captures() {
    let options = MatchOptions::default();
    for (pattern, minimal, input, expected) in [
        (b".*?c".as_slice(), false, b"abc abc".as_slice(), [Some(0..3), None, None]),
        (b".*c", true, b"abc abc", [Some(0..3), None, None]),
        (b".*?c", true, b"abc abc", [Some(0..7), None, None]),
        (b"(.*?).*", false, b"abcdef", [Some(0..6), Some(0..0), None]),
        (b"(.*?)(.*)", true, b"abcdef", [Some(0..6), Some(0..6), Some(6..6)]),
        (b"(a+?)(a*)", false, b"aaaa", [Some(0..4), Some(0..1), Some(1..4)]),
        (b"(a{1,3}?)(a+)", false, b"aaaa", [Some(0..4), Some(0..1), Some(1..4)]),
        (b"(a??)a", false, b"aa", [Some(0..1), Some(0..0), None]),
        (b"b.*?c", false, b"xbaacbc", [Some(1..5), None, None]),
        (b"a.*?z|ab", false, b"abcz", [Some(0..2), None, None]),
    ] {
        let compiled = CaptureRegex::compile(pattern, Syntax::Extended { minimal }).unwrap();
        let mut matcher = compiled.matcher().unwrap();
        let mut slots = [None, None, None];
        assert_eq!(matcher.find_captures(input, options, &mut slots), Ok(true), "{pattern:?}");
        assert_eq!(slots, expected, "{pattern:?}");
    }

    let regex = CaptureRegex::compile(b".*?c", ERE).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let mut one = [None];
    assert_eq!(matcher.find_captures(b"abc abc", options, &mut one), Ok(true));
    assert_eq!(one[0], Some(0..3));
    assert_eq!(matcher.find_captures_longest(b"abc abc", options, &mut one), Ok(true));
    assert_eq!(one[0], Some(0..7));

    let regex = CaptureRegex::compile(b"^((a+?)(a?))*b$", Syntax::Extended { minimal: true }).unwrap();
    let mut groups = [None, None, None, None];
    assert_eq!(regex.matcher().unwrap().find_captures(b"aab", options, &mut groups), Ok(true));
    assert_eq!(groups, [Some(0..3), Some(1..2), Some(1..2), Some(2..2)]);
}


#[test]
fn localized_brackets_preserve_alternative_widths_and_capture_offsets() {
    use crate::{
        encoding::conversion::LocaleCodeset,
        locale_data::{RECORD_MAX, collation::{MAX_LEVELS, read_record, write_record}},
        pattern::portable_class,
    };
    fn rank(rank: u16) -> [u16; MAX_LEVELS] {
        let mut weights = [0; MAX_LEVELS];
        weights[0] = rank;
        weights
    }

    extern crate std;
    use std::boxed::Box;
    let bytes = Box::leak(Box::new([0; RECORD_MAX]));
    let record = write_record(
        LocaleCodeset::UTF8, &[0], &[8],
        [('a', rank(1)), ('c', rank(2)), ('h', rank(3)), ('ä', rank(1))].into_iter(),
        [("ch", rank(2)), ("hchch", rank(3)), ("kh", rank(4))].into_iter(),
        &[], &[], bytes,
    ).and_then(read_record);
    let collation = Some(record.unwrap());
    let options = MatchOptions::default();
    for (pattern, input, expected) in [
        ("[c[.ch.]]h", "ch", Some(0..2)),
        ("[c[.ch.]]h", "chh", Some(0..3)),
        ("[[=c=]]", "ch", Some(0..2)),
        ("[[=a=]]", "zzä", Some(2..4)),
        ("[[=h=]]{2}$", "hhchch", Some(0..6)),
        ("^[[.ch.]]{2}$", "chch", Some(0..4)),
        ("^[^c[.ch.]]", "ch", None),
        ("^[^[.ch.]]", "ch", Some(0..1)),
        ("^[^a]", "ä", Some(0..2)),
        ("^[[:alpha:][.ch.]]$", "ch", Some(0..2)),
        ("^[.]", "", None),
    ] {
        let regex = Regex::compile_with_locale(pattern.as_bytes(), ERE, portable_class, collation, true).unwrap();
        assert_eq!(regex.matcher().unwrap().find_longest(input.as_bytes(), options).unwrap(), expected, "{pattern:?} on {input:?}");
    }
    let symbol = Regex::compile_with_locale(b"^[[.ch.]]$", ERE, portable_class, collation, true).unwrap();
    let ignore_case = MatchOptions { ignore_case: true, ..options };
    assert!(symbol.matcher().unwrap().is_match(b"CH", ignore_case).unwrap());
    let symbol = Regex::compile_with_locale(b"^[[.kh.]]$", ERE, portable_class, collation, true).unwrap();
    assert!(symbol.matcher().unwrap().is_match("KH".as_bytes(), ignore_case).unwrap());
    assert!(!symbol.matcher().unwrap().is_match(b"c\0", options).unwrap());

    let capture = CaptureRegex::compile_with_locale(b"([c[.ch.]])(h?)", ERE, portable_class, collation, true).unwrap();
    let mut output = [None, None, None];
    assert!(capture.matcher().unwrap().find_captures(b"ch", options, &mut output).unwrap());
    assert_eq!(output, [Some(0..2), Some(0..2), Some(2..2)]);

    let backref = CaptureRegex::compile_with_locale(br"^\([[=c=]]\)\1$", Syntax::Basic, portable_class, collation, true).unwrap();
    assert!(backref.matcher().unwrap().find_captures(b"chch", options, &mut output).unwrap());
    assert_eq!(output, [Some(0..4), Some(0..2), None]);

    assert!(matches!(Regex::compile_with_locale(b"[[.unknown.]]", ERE, portable_class, collation, true),
        Err(CompileError::Syntax(error)) if error.kind == crate::regex::ErrorKind::CollatingElement));
}

#[test]
fn utf8_atoms_consume_characters_and_preserve_byte_offsets() {
    let utf8 = |pattern: &str, syntax| {
        Regex::compile_with_locale(pattern.as_bytes(), syntax, crate::pattern::portable_class, None, true).unwrap()
    };
    let options = MatchOptions::default();
    for (pattern, syntax, input, expected) in [
        ("^.$", ERE, "🙂", true),
        ("^..$", ERE, "🙂", false),
        ("^.{2}$", ERE, "ä🙂", true),
        ("^ä{2}$", ERE, "ää", true),
        ("^ä{2}$", ERE, "ä", false),
        (r"^ä\{2\}$", Syntax::Basic, "ää", true),
        ("^猫+$", ERE, "猫猫", true),
        ("^[猫ä]+$", ERE, "猫ä", true),
        ("^[[.ä.]]$", ERE, "ä", true),
        ("^[[=ä=]]$", ERE, "ä", true),
        ("^[[=ä=]]$", ERE, "a", false),
        ("^[^ä]$", ERE, "猫", true),
        ("^[^ä]$", ERE, "ä", false),
    ] {
        let regex = utf8(pattern, syntax);
        assert_eq!(regex.matcher().unwrap().is_match(input.as_bytes(), options).unwrap(), expected,
                   "{pattern:?} on {input:?}");
    }
    let dot = utf8(".", ERE);
    let mut matcher = dot.matcher().unwrap();
    assert_eq!(matcher.find_longest(b"\x80\xc3\xa4", options).unwrap(), Some(1..3));
    assert!(!matcher.is_match(b"\xf0\x9f", options).unwrap());
    assert!(!matcher.is_match(b"\n", MatchOptions { newline_sensitive: true, ..options }).unwrap());
    assert!(matches!(Regex::compile_with_locale(b"x\xc3", ERE, crate::pattern::portable_class, None, true),
        Err(CompileError::Syntax(error)) if error.offset == 1 && error.kind == crate::regex::ErrorKind::Encoding));

    let pattern = r"^\(.\)\1$";
    let compiled = CaptureRegex::compile_with_locale(
        pattern.as_bytes(), Syntax::Basic, crate::pattern::portable_class, None, true,
    ).unwrap();
    let mut captures = [None, None];
    assert!(compiled.matcher().unwrap().find_captures("🙂🙂".as_bytes(), options, &mut captures).unwrap());
    assert_eq!(captures, [Some(0..8), Some(0..4)]);
}


#[test]
fn insensitive_regexes_preserve_actual_widths_and_compare_captures() {
    use crate::{encoding::{Charmap, case::CaseMapping}, pattern::portable_class};
    let flags = MatchOptions { ignore_case: true, ..MatchOptions::default() };
    for (pattern, input, start, end) in [
        ("k{2}", "aKk", 1, 5),
        ("K{2}", "aKK", 1, 5),
        ("[k]", "ΣK", 2, 5),
        ("[[=K=]]", "K", 0, 1),
        ("Σ+", "aσς", 1, 5),
        ("[Ä]", "ä", 0, 2),
    ] {
        let regex = Regex::compile_with_locale(pattern.as_bytes(), ERE, portable_class, None, true).unwrap();
        assert_eq!(regex.matcher().unwrap().find_longest(input.as_bytes(), flags).unwrap(), Some(start..end));
    }

    let regex = CaptureRegex::compile_with_locale(br"^\(k\)\1$", Syntax::Basic, portable_class, None, true).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let mut captures = [None, None];
    assert!(matcher.find_captures("KK".as_bytes(), flags, &mut captures).unwrap());
    assert_eq!(captures, [Some(0..4), Some(0..1)]);
    assert!(matcher.find_captures("KK".as_bytes(), flags, &mut captures).unwrap());
    assert_eq!(captures, [Some(0..4), Some(0..3)]);

    let exact = Regex::compile_with_ctype("ä{2}".as_bytes(), ERE, portable_class, None, CaseMapping::UTF8, false).unwrap();
    assert!(exact.matcher().unwrap().is_match("ää".as_bytes(), MatchOptions::default()).unwrap());
    assert!(!exact.code.iter().any(|op| matches!(op, super::Instruction::Scalar { .. })));

    let cp1251 = CaseMapping::new(Charmap::Windows1251, None);
    let regex = Regex::compile_with_ctype(b"^[\xc0]+$", ERE, portable_class, None, cp1251, true).unwrap();
    let mut matcher = regex.matcher().unwrap();
    assert!(matcher.is_match(b"\xe0\xc0", flags).unwrap());
    assert!(!matcher.is_match(b"\xe0\xc0", MatchOptions::default()).unwrap());
}
