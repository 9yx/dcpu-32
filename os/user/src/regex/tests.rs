extern crate std;

use super::{parse, Error, ErrorKind, Syntax, SyntaxError, Token, RE_DUP_MAX};
use std::vec::Vec;

const ERE: Syntax = Syntax::Extended { minimal: false };

fn tokens(pattern: &[u8], syntax: Syntax) -> (usize, Vec<Token>) {
    let mut result = Vec::new();
    let groups = parse(pattern, syntax, |token| {
        result.push(token);
        Ok::<(), ()>(())
    }).unwrap();
    (groups, result)
}

#[test]
fn basic_groups_references_anchors_and_intervals() {
    use Token::*;
    assert_eq!(tokens(br"^\(a\(b\)\)\2\1\{1,3\}$", Syntax::Basic), (2, Vec::from([
        Start, Open { group: 1 }, Literal(b'a'), Open { group: 2 },
        Literal(b'b'), Close, Close, BackReference(2), BackReference(1),
        Repeat { min: 1, max: Some(3), shortest: false }, End,
    ])));
    assert_eq!(tokens(br"^*\(*\$\)a$z+?|{}", Syntax::Basic).1, [
        Start, Literal(b'*'), Open { group: 1 }, Literal(b'*'), Literal(b'$'), Close,
        Literal(b'a'), Literal(b'$'), Literal(b'z'), Literal(b'+'), Literal(b'?'),
        Literal(b'|'), Literal(b'{'), Literal(b'}'),
    ]);
}

#[test]
fn extended_intervals_and_minimal_repetition() {
    use Token::*;
    let pattern = br"(a|b)+?c??d{255,}?\+";
    for minimal in [false, true] {
        assert_eq!(tokens(pattern, Syntax::Extended { minimal }), (1, Vec::from([
            Open { group: 1 }, Literal(b'a'), Alternative, Literal(b'b'), Close,
            Repeat { min: 1, max: None, shortest: !minimal },
            Literal(b'c'), Repeat { min: 0, max: Some(1), shortest: !minimal },
            Literal(b'd'), Repeat { min: RE_DUP_MAX, max: None, shortest: !minimal },
            Literal(b'+'),
        ])));
        assert_eq!(tokens(b"a*b{2}", Syntax::Extended { minimal }).1, [
            Literal(b'a'), Repeat { min: 0, max: None, shortest: minimal },
            Literal(b'b'), Repeat { min: 2, max: Some(2), shortest: minimal },
        ]);
    }
}

#[test]
fn brackets_are_byte_based_and_apply_case_and_newline_rules() {
    let (_, parsed) = tokens(br"[^]a-c[:digit:][=x=][.#.]\-]", ERE);
    let [Token::Bracket(class)] = parsed.as_slice() else { panic!("{parsed:?}"); };
    for byte in *b"]abc9x#\\-" {
        assert!(!class.matches(byte, false, false));
    }
    assert!(class.matches(b'A', false, false));
    assert!(!class.matches(b'A', true, false));
    assert!(class.matches(0xff, true, true));
    assert!(class.matches(b'\n', false, false));
    assert!(!class.matches(b'\n', false, true));
    assert!(!class.matches(0, false, false));
    let (_, parsed) = tokens(b"[\n[.d.]-f]\xff", Syntax::Basic);
    let [Token::Bracket(class), Token::Literal(0xff)] = parsed.as_slice() else { panic!("{parsed:?}"); };
    assert!(class.matches(b'\n', false, true));
    assert!(class.matches(b'E', true, false));
    assert!(!class.matches(b'c', false, false));
}

#[test]
fn rejects_malformed_patterns_and_surfaces_output_errors() {
    for (pattern, syntax, offset, kind) in [
        (b"a\0".as_slice(), ERE, 1, ErrorKind::Nul),
        (b"\x5c", ERE, 0, ErrorKind::Escape),
        (br"\(a\1\)", Syntax::Basic, 3, ErrorKind::BackReference),
        (br"\3", Syntax::Basic, 0, ErrorKind::BackReference),
        (br"\(", Syntax::Basic, 2, ErrorKind::Parenthesis),
        (b"a{256}", ERE, 1, ErrorKind::Interval),
        (b"a{2,1}", ERE, 1, ErrorKind::Interval),
        (b"a{2", ERE, 1, ErrorKind::Brace),
        (b"*a", ERE, 0, ErrorKind::Repetition),
        (b"a+?*", ERE, 3, ErrorKind::Repetition),
        (b"(a|)", ERE, 3, ErrorKind::Alternative),
        (b"a|", ERE, 2, ErrorKind::Alternative),
        (b"ab[", ERE, 2, ErrorKind::Bracket),
        (b"[z-a]", ERE, 0, ErrorKind::Range),
        (b"[[:xyz:]]", ERE, 0, ErrorKind::CharacterClass),
        (b"[[.abc.]]", ERE, 0, ErrorKind::CollatingElement),
    ] {
        assert_eq!(
            parse(pattern, syntax, |_| Ok::<(), ()>(())),
            Err(Error::Syntax(SyntaxError { offset, kind })),
            "{pattern:?}",
        );
    }
    assert_eq!(parse(b"literal", ERE, |_| Err(17)), Err(Error::Output(17)));
}

#[test]
fn nesting_is_not_limited_by_a_parser_stack() {
    let mut pattern = [b'('; 256];
    pattern[128..].fill(b')');
    let (groups, parsed) = tokens(&pattern, ERE);
    assert_eq!(groups, 128);
    assert_eq!(parsed.len(), 256);
}
