use super::{CompileError, MatchOptions, Regex, Syntax};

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
fn unsupported_backreferences_and_large_expansion_have_explicit_errors() {
    assert!(matches!(Regex::compile(br"\(a\)\1", Syntax::Basic), Err(CompileError::BackReference)));
    assert!(matches!(Regex::compile(b"((a{255}){255}){255}", ERE), Err(CompileError::Space)));
    assert!(matches!(Regex::compile(b"a[", ERE), Err(CompileError::Syntax(_))));
}
