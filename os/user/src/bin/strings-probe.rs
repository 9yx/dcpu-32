#![no_std]
#![no_main]

use core::{ffi::{c_char, CStr}, panic::PanicInfo, ptr};
use dcpu32_guest::StartBlock;
use dcpu32_user::{
    ffi::*, signal::SIGPIPE, vm::{mmap, mprotect, munmap, MAP_ANONYMOUS, MAP_PRIVATE, PAGE_SIZE,
        PROT_NONE, PROT_READ, PROT_WRITE}, EACCES, EILSEQ, EINVAL, ENOENT, ERANGE,
};

#[unsafe(no_mangle)]
unsafe extern "C" fn _start(block: *const StartBlock) -> ! {
    if let Some(block) = unsafe { block.as_ref() } {
        unsafe { environ = block.envp.cast_mut().cast() };
    }
    dcpu32_user::exit(run())
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    dcpu32_user::exit(127)
}

fn copies_and_searches() {
    let mut buffer = [b'?'; 12];
    let dst = buffer.as_mut_ptr().cast::<c_char>();
    let text = c"ababa";
    let high = c"\xff";
    unsafe {
        assert_eq!(strcpy(dst, text.as_ptr()), dst);
        assert_eq!(&buffer[..7], b"ababa\0?");
        assert_eq!(strlen(dst), 5);
        assert_eq!(strchr(dst, i32::from(b'b')), dst.add(1));
        assert_eq!(strrchr(dst, i32::from(b'b')), dst.add(3));
        assert_eq!(strrchr(dst, 0), dst.add(5));
        assert!(strchr(dst, i32::from(b'z')).is_null());
        assert_eq!(strstr(dst, c"ba".as_ptr()), dst.add(1));
        assert_eq!(strstr(dst, c"".as_ptr()), dst);
        assert!(strstr(dst, c"babaa".as_ptr()).is_null());
        assert_eq!(strpbrk(dst, c"zb".as_ptr()), dst.add(1));
        assert_eq!(strspn(dst, c"ba".as_ptr()), 5);
        assert_eq!(strcspn(dst, c"b".as_ptr()), 1);
        assert!(strcmp(high.as_ptr(), c"z".as_ptr()) > 0);
        assert_eq!(strncmp(c"az".as_ptr(), c"ax".as_ptr(), 1), 0);
        assert_eq!(strcasecmp(c"Ab".as_ptr(), c"aB".as_ptr()), 0);
        assert_eq!(strncasecmp(c"Abz".as_ptr(), c"aBx".as_ptr(), 2), 0);
        assert_eq!(stpcpy(dst, c"x".as_ptr()), dst.add(1));
        assert_eq!(strcat(dst, c"ab".as_ptr()), dst);
        assert_eq!(strncat(dst, c"cdE".as_ptr(), 2), dst);
        assert_eq!(CStr::from_ptr(dst).to_bytes(), b"xabcd");
        assert_eq!(strlcpy(dst, c"xyz".as_ptr(), 2), 3);
        assert_eq!(strlcat(dst, c"12345".as_ptr(), 4), 6);
        assert_eq!(CStr::from_ptr(dst).to_bytes(), b"x12");
        assert_eq!(strlcat(ptr::null_mut(), c"a".as_ptr(), 0), 1);
        assert_eq!(stpncpy(dst, c"xy".as_ptr(), 4), dst.add(2));
        assert_eq!(&buffer[..4], b"xy\0\0");
        assert_eq!(stpncpy(dst, text.as_ptr(), 3), dst.add(3));
        assert_eq!(&buffer[..4], b"aba\0");
        assert_eq!(strncpy(dst, c"q".as_ptr(), 5), dst);
        assert_eq!(&buffer[..5], b"q\0\0\0\0");
        let copied = strdup(text.as_ptr());
        assert!(!copied.is_null() && copied != text.as_ptr().cast_mut());
        assert_eq!(CStr::from_ptr(copied), text);
        free(copied.cast());
        let copied = strndup(text.as_ptr(), 2);
        assert_eq!(CStr::from_ptr(copied), c"ab");
        free(copied.cast());
    }
    assert_eq!(ffs(0), 0);
    assert_eq!(ffs(i32::MIN), 32);
    assert_eq!(ffs(6), 2);
    for (value, bit) in [(0, 0), (i32::MIN, 32), (6, 2)] {
        assert_eq!(ffsl(core::hint::black_box(value)), bit);
    }
    for (value, bit) in [(0, 0), (i64::MIN, 64), (1 << 32, 33), (6, 2), (-12, 3)] {
        assert_eq!(ffsll(core::hint::black_box(value)), bit);
    }

    #[repr(align(2))]
    struct Aligned([u8; 8]);
    let source = Aligned(*b"!abcdef!");
    let mut swapped = Aligned(*b"!!!!!!!!");
    unsafe {
        swab(source.0.as_ptr().add(1).cast(), swapped.0.as_mut_ptr().add(1).cast(), 5);
        assert_eq!(&swapped.0, b"!badc!!!");
        swab(source.0.as_ptr().add(1).cast(), swapped.0.as_mut_ptr().add(1).cast(), 6);
        assert_eq!(&swapped.0, b"!badcfe!");
        for count in [isize::MIN, -1, 0, 1] {
            swab(ptr::null(), ptr::null_mut(), core::hint::black_box(count));
        }
    }
}

fn regex_syntax() {
    use dcpu32_user::regex::{parse, Syntax, Token};

    let mut at = 0;
    let pattern = br"\([[:digit:]]\)\1\{1,2\}";
    assert_eq!(parse(pattern, Syntax::Basic, |token| {
        match (at, token) {
            (0, Token::Open { group: 1 }) | (2, Token::Close) | (3, Token::BackReference(1)) => {}
            (1, Token::Bracket(class)) => {
                assert!(class.matches(b'5', false, false));
                assert!(!class.matches(b'A', false, false));
            }
            (4, Token::Repeat { min: 1, max: Some(2), shortest: false }) => {}
            _ => panic!("unexpected BRE token"),
        }
        at += 1;
        Ok::<(), ()>(())
    }), Ok(1));
    assert_eq!(at, 5);

    let mut shortest = false;
    assert_eq!(parse(b"x{2,4}?", Syntax::Extended { minimal: false }, |token| {
        if let Token::Repeat { min: 2, max: Some(4), shortest: prefer_short } = token {
            shortest = prefer_short;
        }
        Ok::<(), ()>(())
    }), Ok(0));
    assert!(shortest);
}

fn regex_matches() {
    use dcpu32_user::regex::{CaptureRegex, MatchOptions, Regex, Syntax};

    let regex = Regex::compile(b"^([a-z]+[[:digit:]]{2}|end)$", Syntax::Extended { minimal: false }).unwrap();
    let mut matcher = regex.matcher().unwrap();
    let flags = MatchOptions { ignore_case: true, newline_sensitive: true, ..MatchOptions::default() };
    assert!(matcher.is_match(b"xyz\nTaG42\n0", flags).unwrap());
    assert!(!matcher.is_match(b"TaG4\nending", flags).unwrap());
    assert!(matcher.is_match(b"END", flags).unwrap());
    assert_eq!(matcher.find_longest(b"xyz\nTaG42\n0", flags), Ok(Some(4..9)));

    let regex = Regex::compile(br"^\(ab\)\{2,3\}$", Syntax::Basic).unwrap();
    let mut matcher = regex.matcher().unwrap();
    assert!(matcher.is_match(b"ababab", MatchOptions::default()).unwrap());
    assert!(!matcher.is_match(b"ab", MatchOptions::default()).unwrap());

    let regex = Regex::compile(br"\(a*\)\1b", Syntax::Basic).unwrap();
    assert_eq!(
        regex.matcher().unwrap().find_longest(b"#aaaaab", MatchOptions::default()),
        Ok(Some(2..7)),
    );

    let regex = CaptureRegex::compile(b"^(a(b)?){2}()$", Syntax::Extended { minimal: false }).unwrap();
    let mut groups = [None, None, None, None];
    assert_eq!(regex.matcher().unwrap().find_unique_captures(
        b"aba", MatchOptions::default(), &mut groups,
    ), Ok(true));
    assert_eq!(groups, [Some(0..3), Some(2..3), None, Some(3..3)]);

    let regex = CaptureRegex::compile(b".*(.*)", Syntax::Extended { minimal: false }).unwrap();
    assert_eq!(regex.matcher().unwrap().find_captures_longest(
        b"abcd", MatchOptions::default(), &mut groups,
    ), Ok(true));
    assert_eq!(groups, [Some(0..4), Some(4..4), None, None]);
}

fn regex_c_abi() {
    use core::mem::MaybeUninit;
    use dcpu32_user::ffi;

    let mut regex = MaybeUninit::<ffi::RegexResult>::uninit();
    let mut output = [MaybeUninit::<ffi::RegexMatch>::uninit(); 5];
    let ptr = output.as_mut_ptr().cast();
    unsafe {
        assert_eq!(ffi::regcomp(regex.as_mut_ptr(), c"(.*?)(c)(z)?".as_ptr(), ffi::REG_EXTENDED), 0);
        assert_eq!((*regex.as_ptr()).re_nsub, 3);
        assert_eq!(ffi::regexec(regex.as_ptr(), c"abc abc".as_ptr(), 5, ptr, 0), 0);
        assert_eq!(output.map(|value| {
            let value = value.assume_init();
            (value.rm_so, value.rm_eo)
        }), [(0, 3), (0, 2), (2, 3), (-1, -1), (-1, -1)]);
        assert_eq!(ffi::regexec(regex.as_ptr(), c"a".as_ptr(), 0, core::ptr::null_mut(), 0), ffi::REG_NOMATCH);
        let errno = ffi::__dcpu_errno_location();
        errno.write(37);
        ffi::regfree(regex.as_mut_ptr());
        assert_eq!(errno.read(), 37);

        assert_eq!(ffi::regcomp(regex.as_mut_ptr(), c"^abc$".as_ptr(), ffi::REG_NOSUB | ffi::REG_NEWLINE | ffi::REG_ICASE), 0);
        assert_eq!(ffi::regexec(regex.as_ptr(), c"x\nABC\ny".as_ptr(), 9, core::ptr::null_mut(), ffi::REG_NOTBOL | ffi::REG_NOTEOL), 0);
        ffi::regfree(regex.as_mut_ptr());

        let code = ffi::regcomp(regex.as_mut_ptr(), c"a{3,1}".as_ptr(), ffi::REG_EXTENDED);
        assert_eq!(code, ffi::REG_BADBR);
        let size = ffi::regerror(code, core::ptr::null(), core::ptr::null_mut(), 0);
        let mut error = [0xffu8; 5];
        assert_eq!(ffi::regerror(code, regex.as_ptr(), error.as_mut_ptr().cast(), 4), size);
        assert_eq!(&error, b"Inv\0\xff");
    }
}

fn option_arguments() {
    let tokens = [c"ro".as_ptr().cast_mut(), c"size".as_ptr().cast_mut(), ptr::null_mut()];
    let mut buffer = *b"ro,size=64=k,size=,sizeable=guess,extra,ro\0";
    let start = buffer.as_mut_ptr().cast::<c_char>();
    let mut cursor = start;
    let mut value = ptr::null_mut();
    unsafe {
        __dcpu_errno_location().write(ERANGE as i32);
        for (index, expected) in [
            (0, None),
            (1, Some(c"64=k")),
            (1, Some(c"")),
            (-1, Some(c"guess")),
            (-1, None),
            (0, None),
        ] {
            assert_eq!(getsubopt(&mut cursor, tokens.as_ptr(), &mut value), index);
            assert_eq!((!value.is_null()).then(|| CStr::from_ptr(value)), expected);
        }
        assert_eq!(cursor, start.add(buffer.len() - 1));
        assert_eq!(__dcpu_errno_location().read(), ERANGE as i32);
    }
    assert_eq!(&buffer, b"ro\0size=64=k\0size=\0sizeable=guess\0extra\0ro\0");
}

fn bytes_and_tokenization() {
    let data = b"\0a\xffb\0";
    let mut buffer = [b'!'; 8];
    let dst = buffer.as_mut_ptr();
    unsafe {
        assert_eq!(memchr(data.as_ptr().cast(), -1, data.len()), data.as_ptr().add(2).cast_mut().cast());
        assert_eq!(memmem(data.as_ptr().cast(), data.len(), b"b\0".as_ptr().cast(), 2),
                   data.as_ptr().add(3).cast_mut().cast());
        assert_eq!(memmem(data.as_ptr().cast(), data.len(), ptr::null(), 0), data.as_ptr().cast_mut().cast());
        assert_eq!(memccpy(dst.cast(), data.as_ptr().cast(), 255, data.len()), dst.add(3).cast());
    }
    assert_eq!(&buffer, b"\0a\xff!!!!!");

    let mut a = *b",,ab:cd,,\0";
    let mut b = *b"uno dos\0";
    let mut saved_a = ptr::null_mut();
    let mut saved_b = ptr::null_mut();
    unsafe {
        let first = strtok_r(a.as_mut_ptr().cast(), c",".as_ptr(), &mut saved_a);
        assert_eq!(CStr::from_ptr(first), c"ab:cd");
        let other = strtok_r(b.as_mut_ptr().cast(), c" ".as_ptr(), &mut saved_b);
        assert_eq!(CStr::from_ptr(other), c"uno");
        assert!(strtok_r(ptr::null_mut(), c",".as_ptr(), &mut saved_a).is_null());
        assert_eq!(CStr::from_ptr(strtok_r(ptr::null_mut(), c" ".as_ptr(), &mut saved_b)), c"dos");
        let mut words = *b"hi:there,friend\0";
        assert_eq!(CStr::from_ptr(strtok(words.as_mut_ptr().cast(), c":".as_ptr())), c"hi");
        assert_eq!(CStr::from_ptr(strtok(ptr::null_mut(), c",".as_ptr())), c"there");
        assert_eq!(CStr::from_ptr(strtok(ptr::null_mut(), c",".as_ptr())), c"friend");
        assert!(strtok(ptr::null_mut(), c",".as_ptr()).is_null());
    }
}

fn page_boundary() {
    let page = PAGE_SIZE as usize;
    unsafe {
        let map = mmap(ptr::null_mut(), page * 2, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0).unwrap();
        let past = map.add(page);
        let edge = past.sub(4);
        ptr::copy_nonoverlapping(b"WXYZ".as_ptr(), edge, 4);
        mprotect(past, page, PROT_NONE).unwrap();
        let string = edge.cast::<c_char>();
        let mut output = [0; 7];
        assert_eq!(strnlen(string, 4), 4);
        assert_eq!(strnlen(past.cast(), 0), 0);
        assert_eq!(strncmp(string, c"WXYZ-other".as_ptr(), 4), 0);
        assert_eq!(strncasecmp(string, c"wxyz-other".as_ptr(), 4), 0);
        assert_eq!(stpncpy(output.as_mut_ptr().cast(), string, 4), output.as_mut_ptr().cast::<c_char>().add(4));
        assert_eq!(&output[..4], b"WXYZ");
        assert!(memchr(edge.cast(), 0, 4).is_null());
        assert_eq!(strlcat(string, c"no".as_ptr(), 4), 6);
        edge.add(3).write(0);
        assert_eq!(strlen(string), 3);
        assert_eq!(strnlen(string, usize::MAX), 3);
        assert_eq!(strncpy(output.as_mut_ptr().cast(), string, 7), output.as_mut_ptr().cast());
        assert_eq!(&output, b"WXY\0\0\0\0");
        let wide = edge.cast::<Wchar>();
        wide.write(0x1042);
        let sample = [0x1042, 0x1043, 0];
        let mut copied = [0; 2];
        assert_eq!(wcsnlen(wide, 1), 1);
        assert_eq!(wcsnlen(past.cast(), 0), 0);
        assert_eq!(wcsncmp(wide, sample.as_ptr(), 1), 0);
        assert_eq!(wcpncpy(copied.as_mut_ptr(), wide, 1), copied.as_mut_ptr().add(1));
        assert_eq!(copied, [0x1042, 0]);
        assert!(wmemchr(wide, 0, 1).is_null());
        assert_eq!(wcslcat(wide, sample.as_ptr(), 1), 3);
        let prefix = wide.sub(2);
        prefix.write(48);
        prefix.add(1).write(120);
        wide.write(0);
        let mut end = ptr::null_mut();
        assert_eq!(wcstol(prefix, &mut end, 0), 0);
        assert_eq!(end, prefix.add(1));
        let digits = past.sub(6);
        ptr::copy_nonoverlapping(b".....0".as_ptr(), digits, 6);
        assert_eq!(a64l(digits.cast()), i32::MIN);
        munmap(map, page * 2).unwrap();
    }
}

fn errors() {
    let mut message = [0u8; 64];
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(ENOENT as i32);
        assert_eq!(CStr::from_ptr(strerror(EACCES as i32)), c"Permission denied");
        assert_eq!(errno.read(), ENOENT as i32);
        assert_eq!(strerror_r(EACCES as i32, message.as_mut_ptr().cast(), message.len()), 0);
        assert_eq!(CStr::from_ptr(message.as_ptr().cast()), c"Permission denied");
        assert_eq!(strerror_r(EACCES as i32, message.as_mut_ptr().cast(), 4), ERANGE as i32);
        assert_eq!(&message[..4], b"Per\0");
        assert_eq!(strerror_r(4096, message.as_mut_ptr().cast(), message.len()), EINVAL as i32);
        assert_eq!(CStr::from_ptr(message.as_ptr().cast()), c"Unknown error");
        assert_eq!(errno.read(), ENOENT as i32);
        use dcpu32_user::{
            EBADMSG, ECANCELED, EDQUOT, EHOSTUNREACH, EMULTIHOP, ENETDOWN, ENETRESET,
            ENETUNREACH, ENOLINK, ENOTRECOVERABLE, EOWNERDEAD, EPROTO, ESOCKTNOSUPPORT,
            ESTALE, ETXTBSY, EWOULDBLOCK,
        };
        for code in [
            EBADMSG, ECANCELED, EDQUOT, EHOSTUNREACH, EMULTIHOP, ENETDOWN, ENETRESET,
            ENETUNREACH, ENOLINK, ENOTRECOVERABLE, EOWNERDEAD, EPROTO, ESOCKTNOSUPPORT,
            ESTALE, ETXTBSY, EWOULDBLOCK,
        ] {
            let description = CStr::from_ptr(strerror(code as i32));
            assert_ne!(description, c"Unknown error");
            assert_eq!(strerror_r(code as i32, message.as_mut_ptr().cast(), message.len()), 0);
            assert_eq!(CStr::from_ptr(message.as_ptr().cast()), description);
            assert_eq!(errno.read(), ENOENT as i32);
        }
        assert_eq!(CStr::from_ptr(strsignal(SIGPIPE)), c"Broken pipe");
        perror(c"strings".as_ptr());
        assert_eq!(errno.read(), ENOENT as i32);
    }
}

fn character_types_and_locale() {
    type Class = extern "C" fn(i32) -> i32;
    type LocalClass = unsafe extern "C" fn(i32, *mut Locale) -> i32;

    let classes: [(Class, LocalClass); 12] = [
        (isalnum, isalnum_l), (isalpha, isalpha_l), (isblank, isblank_l),
        (iscntrl, iscntrl_l), (isdigit, isdigit_l), (isgraph, isgraph_l),
        (islower, islower_l), (isprint, isprint_l), (ispunct, ispunct_l),
        (isspace, isspace_l), (isupper, isupper_l), (isxdigit, isxdigit_l),
    ];
    let locale = unsafe { newlocale(LC_ALL_MASK, c"C".as_ptr(), ptr::null_mut()) };
    assert!(!locale.is_null());
    for byte in -1..=255 {
        let lower = (97..=122).contains(&byte);
        let upper = (65..=90).contains(&byte);
        let digit = (48..=57).contains(&byte);
        let alpha = lower || upper;
        let graph = (33..=126).contains(&byte);
        let expected = [
            alpha || digit, alpha, matches!(byte, 9 | 32), matches!(byte, 0..=31 | 127),
            digit, graph, lower, graph || byte == 32, graph && !(alpha || digit),
            matches!(byte, 9..=13 | 32), upper, digit || matches!(byte, 65..=70 | 97..=102),
        ];
        for ((class, explicit), expected) in classes.into_iter().zip(expected) {
            assert_eq!(class(byte) != 0, expected);
            assert_eq!(unsafe { explicit(byte, locale) } != 0, expected);
        }
        let low = if upper { byte + 32 } else { byte };
        let high = if lower { byte - 32 } else { byte };
        assert_eq!((tolower(byte), unsafe { tolower_l(byte, locale) }), (low, low));
        assert_eq!((toupper(byte), unsafe { toupper_l(byte, locale) }), (high, high));
    }
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(ERANGE as i32);
        assert_eq!(strcasecmp_l(c"Ab".as_ptr(), c"aB".as_ptr(), locale), 0);
        assert_eq!(strncasecmp_l(c"AbX".as_ptr(), c"abY".as_ptr(), 2, locale), 0);
        assert_eq!(CStr::from_ptr(strerror_l(ENOENT as i32, locale)), c"No such file or directory");
        assert_eq!(errno.read(), ERANGE as i32);
        assert_eq!(CStr::from_ptr(strerror_l(i32::MAX, locale)), c"Unknown error");
        assert_eq!(errno.read(), EINVAL as i32);
        freelocale(locale);
    }
}

fn wide_character_types() {
    type Narrow = extern "C" fn(i32) -> i32;
    type Wide = extern "C" fn(Wint) -> i32;
    type LocalWide = unsafe extern "C" fn(Wint, *mut Locale) -> i32;
    let classes: [(&CStr, Narrow, Wide, LocalWide); 12] = [
        (c"alnum", isalnum, iswalnum, iswalnum_l),
        (c"alpha", isalpha, iswalpha, iswalpha_l),
        (c"blank", isblank, iswblank, iswblank_l),
        (c"cntrl", iscntrl, iswcntrl, iswcntrl_l),
        (c"digit", isdigit, iswdigit, iswdigit_l),
        (c"graph", isgraph, iswgraph, iswgraph_l),
        (c"lower", islower, iswlower, iswlower_l),
        (c"print", isprint, iswprint, iswprint_l),
        (c"punct", ispunct, iswpunct, iswpunct_l),
        (c"space", isspace, iswspace, iswspace_l),
        (c"upper", isupper, iswupper, iswupper_l),
        (c"xdigit", isxdigit, iswxdigit, iswxdigit_l),
    ];
    let locale = unsafe { newlocale(LC_ALL_MASK, c"C".as_ptr(), ptr::null_mut()) };
    assert!(!locale.is_null());
    let descriptors = classes.map(|(name, _, _, _)| unsafe {
        (wctype(name.as_ptr()), wctype_l(name.as_ptr(), locale))
    });
    let lower = unsafe { wctrans_l(c"tolower".as_ptr(), locale) };
    let upper = unsafe { wctrans(c"toupper".as_ptr()) };
    assert_ne!(lower, 0);
    assert_ne!(upper, 0);
    for wc in (0..=255).chain([0x10441, 0x10461, 0x8000_0041, WEOF]) {
        for ((_, narrow, wide, local), (desc, explicit)) in classes.into_iter().zip(descriptors) {
            assert_ne!(desc, 0);
            assert_ne!(explicit, 0);
            let expected = if wc <= 255 { narrow(wc as i32) } else { 0 };
            assert_eq!(wide(wc), expected);
            assert_eq!(unsafe { local(wc, locale) }, expected);
            assert_eq!(iswctype(wc, desc), expected);
            assert_eq!(unsafe { iswctype_l(wc, explicit, locale) }, expected);
        }
        let low = if wc <= 255 { tolower(wc as i32) as Wint } else { wc };
        let high = if wc <= 255 { toupper(wc as i32) as Wint } else { wc };
        unsafe {
            assert_eq!((towlower(wc), towlower_l(wc, locale), towctrans_l(wc, lower, locale)), (low, low, low));
            assert_eq!((towupper(wc), towupper_l(wc, locale), towctrans(wc, upper)), (high, high, high));
        }
    }
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(ERANGE as i32);
        assert_eq!(wctype(c"Alpha".as_ptr()), 0);
        assert_eq!(wctype_l(c"emoji".as_ptr(), locale), 0);
        assert_eq!(wctrans(c"casefold".as_ptr()), 0);
        assert_eq!(wctrans_l(c"casefold".as_ptr(), locale), 0);
        assert_eq!(iswctype(u32::from(b'A'), 0), 0);
        assert_eq!(iswctype_l(u32::from(b'A'), 0, locale), 0);
        assert_eq!(towctrans(u32::from(b'A'), 0), u32::from(b'A'));
        assert_eq!(towctrans_l(WEOF, 0, locale), WEOF);
        assert_eq!(errno.read(), ERANGE as i32);
        freelocale(locale);
    }
}

fn multibyte_conversions() {
    let mut state = MbState::default();
    let mut wide = -1;
    let mut one = b'?';
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(ERANGE as i32);
        for byte in 0..=255u8 {
            let input = &byte as *const u8;
            let wc = i32::from(byte);
            assert_eq!(btowc(wc), wc as Wint);
            assert_eq!(wctob(wc as Wint), wc);
            assert_eq!(mbrtowc(&mut wide, input.cast(), 1, &mut state), usize::from(byte != 0));
            assert_eq!(wide, wc);
            assert_eq!(wcrtomb((&mut one as *mut u8).cast(), wide, &mut state), 1);
            assert_eq!(one, byte);
        }
        assert_eq!(btowc(-1), WEOF);
        assert_eq!(wctob(WEOF), -1);
        assert_eq!(wctob(256), -1);
        wide = -1;
        assert_eq!(mbrtowc(&mut wide, c"A".as_ptr(), 0, &mut state), usize::MAX - 1);
        assert_eq!(mbrlen(c"A".as_ptr(), 0, &mut state), usize::MAX - 1);
        assert_eq!(mblen(c"A".as_ptr(), 0), -1);
        assert_eq!(mbtowc(&mut wide, c"A".as_ptr(), 0), -1);
        assert_eq!(errno.read(), ERANGE as i32);
        assert_eq!(mbrtowc(&mut wide, ptr::null(), 0, &mut state), 0);
        assert_eq!(wide, -1);
        assert_eq!(wcrtomb(ptr::null_mut(), 0x100, &mut state), 1);
        assert_eq!(mbsinit(&state), 1);
        assert_eq!(mbsinit(ptr::null()), 1);

        let input = b"A\xff\0";
        let mut cursor = input.as_ptr().cast::<c_char>();
        let mut decoded = [-1; 4];
        assert_eq!(mbsrtowcs(ptr::null_mut(), &mut cursor, 0, &mut state), 2);
        assert_eq!(cursor, input.as_ptr().cast());
        assert_eq!(mbsnrtowcs(decoded.as_mut_ptr(), &mut cursor, 1, 4, &mut state), 1);
        assert_eq!(cursor, input.as_ptr().add(1).cast());
        assert_eq!(mbsrtowcs(decoded.as_mut_ptr().add(1), &mut cursor, 1, &mut state), 1);
        assert_eq!(cursor, input.as_ptr().add(2).cast());
        assert_eq!(mbsrtowcs(decoded.as_mut_ptr().add(2), &mut cursor, 1, &mut state), 0);
        assert!(cursor.is_null());
        assert_eq!(decoded, [65, 255, 0, -1]);
        assert_eq!(mbstowcs(ptr::null_mut(), input.as_ptr().cast(), 0), 2);
        assert_eq!(mbstowcs(decoded.as_mut_ptr(), input.as_ptr().cast(), 2), 2);
        assert_eq!(mblen(input.as_ptr().add(1).cast(), 1), 1);
        assert_eq!(mbtowc(&mut wide, input.as_ptr().add(1).cast(), 1), 1);
        assert_eq!(wide, 255);
        assert_eq!(wctomb(ptr::null_mut(), 0x100), 0);

        let mut source = decoded.as_ptr();
        let mut output = [b'?'; 4];
        assert_eq!(wcsrtombs(ptr::null_mut(), &mut source, 0, &mut state), 2);
        assert_eq!(source, decoded.as_ptr());
        let target = output.as_mut_ptr().cast::<c_char>();
        assert_eq!(wcsnrtombs(target, &mut source, 1, 4, &mut state), 1);
        assert_eq!(source, decoded.as_ptr().add(1));
        assert_eq!(wcsrtombs(target.add(1), &mut source, 2, &mut state), 1);
        assert!(source.is_null());
        assert_eq!(&output, b"A\xff\0?");
        assert_eq!(wcstombs(ptr::null_mut(), decoded.as_ptr(), 0), 2);
        assert_eq!(wcstombs(target, decoded.as_ptr(), 3), 2);
        assert_eq!(errno.read(), ERANGE as i32);

        let invalid = [65, 256, 0];
        let mut source = invalid.as_ptr();
        assert_eq!(wcsrtombs(ptr::null_mut(), &mut source, 0, &mut state), usize::MAX);
        assert_eq!(source, invalid.as_ptr());
        assert_eq!(errno.read(), dcpu32_user::EILSEQ as i32);
        assert_eq!(wcsrtombs(target, &mut source, 4, &mut state), usize::MAX);
        assert_eq!(source, invalid.as_ptr().add(1));
        assert_eq!(wcrtomb(target, -1, &mut state), usize::MAX);
        assert_eq!(errno.read(), dcpu32_user::EILSEQ as i32);
    }
}

fn wide_string_operations() {
    let source = [65, 0x1042, 65, 0];
    let needle = [0x1042, 65, 0];
    let mut buffer = [0x999; 8];
    let dst = buffer.as_mut_ptr();
    unsafe {
        assert_eq!(wcpcpy(dst, source.as_ptr()), dst.add(3));
        assert_eq!(wcslen(dst), 3);
        assert_eq!(wcschr(dst, 0), dst.add(3));
        assert_eq!(wcsrchr(dst, 65), dst.add(2));
        assert_eq!(wcspbrk(dst, needle.as_ptr()), dst);
        assert_eq!(wcscspn(dst, [0x1042, 0].as_ptr()), 1);
        assert_eq!(wcsspn(dst, needle.as_ptr()), 3);
        assert_eq!(wcsstr(dst, needle.as_ptr()), dst.add(1));
        assert!(wcsstr(dst, [65, 65, 0].as_ptr()).is_null());
        assert_eq!(wcscasecmp(dst, [97, 0x1042, 97, 0].as_ptr()), 0);

        let copy = wcsdup(dst);
        assert!(!copy.is_null() && copy != dst);
        assert_eq!(wcscmp(copy, dst), 0);
        free(copy.cast());

        assert_eq!(wcpncpy(dst, needle.as_ptr(), 4), dst.add(2));
        assert_eq!(&buffer[..5], &[0x1042, 65, 0, 0, 0x999]);
        assert_eq!(wcslcpy(dst, source.as_ptr(), 2), 3);
        assert_eq!(wcslcat(dst, needle.as_ptr(), 3), 3);
        assert_eq!(&buffer[..3], &[65, 0x1042, 0]);

        assert_eq!(wmemmove(dst.add(1), dst, 3), dst.add(1));
        assert_eq!(&buffer[..4], &[65, 65, 0x1042, 0]);
        assert_eq!(wmemmove(dst, dst.add(1), 3), dst);
        assert_eq!(&buffer[..4], &[65, 0x1042, 0, 0]);
        assert_eq!(wmemset(dst.add(3), 0x1234, 2), dst.add(3));
        assert_eq!(wmemchr(dst, 0x1234, 5), dst.add(3));
        let other = [65, 0x1042, 0, 0x1235, 0];
        assert!(wmemcmp(dst, other.as_ptr(), 5) < 0);
        assert_eq!(wcscmp(dst, other.as_ptr()), 0);
        assert_eq!(wcwidth(0), 0);
        assert_eq!(wcswidth(dst, 1), 1);
        assert_eq!(wcswidth(dst, 2), -1);

        let delimiter = [0x1042, 0];
        let mut saved = ptr::null_mut();
        let mut tokens = [0x1042, 65, 0x1042, 0x1043, 66, 0];
        let tokens = tokens.as_mut_ptr();
        assert_eq!(wcstok(tokens, delimiter.as_ptr(), &mut saved), tokens.add(1));
        assert_eq!(tokens.add(2).read(), 0);
        assert_eq!(wcstok(ptr::null_mut(), [0x1043, 0].as_ptr(), &mut saved), tokens.add(4));
        assert!(wcstok(ptr::null_mut(), delimiter.as_ptr(), &mut saved).is_null());
    }
}

fn wide_integer_conversions() {
    fn wide<const N: usize>(bytes: &[u8; N]) -> [Wchar; N] {
        bytes.map(Wchar::from)
    }

    unsafe {
        let errno = __dcpu_errno_location();
        let mut end = ptr::null_mut();
        let hex = wide(b" \t-0X7fa!\0");
        errno.write(0);
        assert_eq!(wcstol(hex.as_ptr(), &mut end, 0), -0x7fa);
        assert_eq!(end, hex.as_ptr().add(8).cast_mut());
        assert_eq!(errno.read(), 0);

        let non_ascii = [52, 0x0131, 0];
        assert_eq!(wcstol(non_ascii.as_ptr(), &mut end, 10), 4);
        assert_eq!(end, non_ascii.as_ptr().add(1).cast_mut());

        let invalid = wide(b"  -x\0");
        assert_eq!(wcstoul(invalid.as_ptr(), &mut end, 10), 0);
        assert_eq!(end, invalid.as_ptr().cast_mut());
        assert_eq!(wcstol(hex.as_ptr(), ptr::null_mut(), 1), 0);
        assert_eq!(errno.read(), EINVAL as i32);

        let overflow = wide(b"21474836480!\0");
        assert_eq!(wcstol(overflow.as_ptr(), &mut end, 10), i32::MAX);
        assert_eq!(end, overflow.as_ptr().add(11).cast_mut());
        assert_eq!(errno.read(), ERANGE as i32);

        let signed_min = wide(b"-9223372036854775808\0");
        errno.write(0);
        assert_eq!(wcstoll(signed_min.as_ptr(), ptr::null_mut(), 10), i64::MIN);
        assert_eq!(errno.read(), 0);
        let minus_one = wide(b"-1\0");
        assert_eq!(wcstoul(minus_one.as_ptr(), ptr::null_mut(), 10), u32::MAX);
        assert_eq!(errno.read(), 0);

        let unsigned_max = wide(b"18446744073709551615\0");
        assert_eq!(wcstoull(unsigned_max.as_ptr(), ptr::null_mut(), 10), u64::MAX);
        assert_eq!(errno.read(), 0);
        let unsigned_overflow = wide(b"184467440737095516160!\0");
        assert_eq!(wcstoull(unsigned_overflow.as_ptr(), &mut end, 10), u64::MAX);
        assert_eq!(end, unsigned_overflow.as_ptr().add(21).cast_mut());
        assert_eq!(errno.read(), ERANGE as i32);
    }
}

fn floating_conversions() {
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(0);
        let text = c"  -1.25e+tail";
        let mut end = ptr::null_mut();
        assert_eq!(strtod(text.as_ptr(), &mut end).to_bits(), (-1.25f64).to_bits());
        assert_eq!(atof(text.as_ptr()).to_bits(), (-1.25f64).to_bits());
        assert_eq!(atof(c"-0x0p0".as_ptr()).to_bits(), 1u64 << 63);
        assert_eq!(end, text.as_ptr().add(7).cast_mut());
        assert_eq!(errno.read(), 0);

        let float = c"1.00000005960464477539062500000000001";
        assert_eq!(strtof(float.as_ptr(), ptr::null_mut()).to_bits(), 0x3f80_0001);
        assert_eq!(strtold(c"0x1.8".as_ptr(), ptr::null_mut()).to_bits(), 1.5f64.to_bits());
        assert_eq!(strtod(c"-0x1p-1075".as_ptr(), ptr::null_mut()).to_bits(), 1u64 << 63);
        assert_eq!(errno.read(), ERANGE as i32);
        errno.write(0);
        assert_eq!(strtof(c"1e500".as_ptr(), ptr::null_mut()).to_bits(), f32::INFINITY.to_bits());
        assert_eq!(errno.read(), ERANGE as i32);

        let text = [45, 50, 46, 53, 0x0131, 0];
        let mut wide_end = ptr::null_mut();
        errno.write(0);
        assert_eq!(wcstod(text.as_ptr(), &mut wide_end).to_bits(), (-2.5f64).to_bits());
        assert_eq!(wide_end, text.as_ptr().add(4).cast_mut());
        assert_eq!(errno.read(), 0);

        let wide = b"0x1.000001p0\0".map(Wchar::from);
        assert_eq!(wcstof(wide.as_ptr(), ptr::null_mut()).to_bits(), 1.0f32.to_bits());
        let nan = b"-NAN(tag)rest\0".map(Wchar::from);
        assert_eq!(wcstold(nan.as_ptr(), &mut wide_end).to_bits(), 0xfff8_0000_0000_0000);
        assert_eq!(wide_end, nan.as_ptr().add(9).cast_mut());

        let mut long = [48; 160];
        long[158] = 50;
        long[159] = 0;
        assert_eq!(wcstod(long.as_ptr(), &mut wide_end).to_bits(), 2.0f64.to_bits());
        assert_eq!(wide_end, long.as_ptr().add(159).cast_mut());
    }
}

fn radix64_conversions() {
    let text = l64a(0);
    for (number, expected) in [
        (0, c""), (1, c"/"), (2, c"0"), (12, c"A"), (38, c"a"), (63, c"z"),
        (64, c"./"), (4096, c"../"), (i32::MAX, c"zzzzz/"), (i32::MIN, c".....0"),
    ] {
        assert_eq!(l64a(number), text);
        unsafe {
            assert_eq!(CStr::from_ptr(text), expected);
            assert_eq!(a64l(text), number);
        }
    }
    unsafe {
        assert_eq!(a64l(c"zzzzz/ignored".as_ptr()), i32::MAX);
        assert_eq!(l64a(1), text);
        assert_eq!(CStr::from_ptr(text), c"/");
    }
}

fn max_integer_operations() {
    use core::hint::black_box;

    assert_eq!(abs(black_box(-123)), 123);
    assert_eq!(labs(black_box(-2_000_000_000)), 2_000_000_000);
    assert_eq!(llabs(black_box(-4_294_967_297)), 4_294_967_297);
    let result = div(black_box(-11), black_box(-3));
    assert_eq!((result.quot, result.rem), (3, -2));
    let result = ldiv(black_box(11), black_box(-3));
    assert_eq!((result.quot, result.rem), (-3, 2));
    let result = lldiv(black_box(-4_294_967_297), black_box(3));
    assert_eq!((result.quot, result.rem), (-1_431_655_765, -2));

    let result = imaxdiv(core::hint::black_box(-4_294_967_297), core::hint::black_box(3));
    assert_eq!((result.quot, result.rem), (-1_431_655_765, -2));
    assert_eq!(imaxabs(-4_294_967_297), 4_294_967_297);
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(0);
        let text = c"-9223372036854775808!";
        let mut end = ptr::null_mut();
        assert_eq!(strtoimax(text.as_ptr(), &mut end, 10), i64::MIN);
        assert_eq!(end, text.as_ptr().add(20).cast_mut());
        assert_eq!(strtoumax(c"0xffffffffffffffff".as_ptr(), ptr::null_mut(), 0), u64::MAX);
        assert_eq!(errno.read(), 0);

        let wide = b"184467440737095516160!\0".map(Wchar::from);
        let mut wide_end = ptr::null_mut();
        assert_eq!(wcstoumax(wide.as_ptr(), &mut wide_end, 10), u64::MAX);
        assert_eq!(wide_end, wide.as_ptr().add(21).cast_mut());
        assert_eq!(errno.read(), ERANGE as i32);
        let wide = b" -0x8000000000000000!\0".map(Wchar::from);
        errno.write(0);
        assert_eq!(wcstoimax(wide.as_ptr(), &mut wide_end, 0), i64::MIN);
        assert_eq!(wide_end, wide.as_ptr().add(20).cast_mut());
        assert_eq!(errno.read(), 0);
    }
}

fn pathname_components() {
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(ERANGE as i32);
        for function in [basename, dirname as unsafe extern "C" fn(*mut c_char) -> *mut c_char] {
            assert_eq!(CStr::from_ptr(function(ptr::null_mut())), c".");
            assert_eq!(CStr::from_ptr(function([0u8].as_mut_ptr().cast())), c".");
            let mut root = *b"//\0";
            assert_eq!(CStr::from_ptr(function(root.as_mut_ptr().cast())), c"/");
        }
        let mut path = *b"/missing//\xff/../leaf///\0";
        let result = dirname(path.as_mut_ptr().cast());
        assert_eq!(result, path.as_mut_ptr().cast::<c_char>());
        assert_eq!(CStr::from_ptr(result).to_bytes(), b"/missing//\xff/..");
        let mut path = *b"nonexistent//\xff///\0";
        let result = basename(path.as_mut_ptr().cast());
        assert_eq!(result, path.as_mut_ptr().add(13).cast::<c_char>());
        assert_eq!(CStr::from_ptr(result).to_bytes(), b"\xff");
        let mut path = *b"leaf///\0";
        assert_eq!(CStr::from_ptr(dirname(path.as_mut_ptr().cast())), c".");
        let mut path = *b"///leaf///\0";
        let root = dirname(path.as_mut_ptr().cast());
        assert_eq!(root, path.as_mut_ptr().cast::<c_char>());
        assert_eq!(CStr::from_ptr(root), c"/");
        assert_eq!(errno.read(), ERANGE as i32);
    }
}

fn iconv_conversions() {
    use core::{ffi::c_void, mem::MaybeUninit};
    use dcpu32_user::{E2BIG, EBADF, EILSEQ};

    fn convert(cd: *mut c_void, input: &[u8], output: &mut [u8]) -> (usize, usize, usize) {
        let start = input.as_ptr().cast::<c_char>().cast_mut();
        let destination = output.as_mut_ptr().cast::<c_char>();
        let (mut source, mut target) = (start, destination);
        let (mut remaining, mut capacity) = (input.len(), output.len());
        let result = unsafe { iconv(cd, &mut source, &mut remaining, &mut target, &mut capacity) };
        let consumed = input.len() - remaining;
        let written = output.len() - capacity;
        assert_eq!(source, start.wrapping_add(consumed));
        assert_eq!(target, destination.wrapping_add(written));
        (result, consumed, written)
    }

    let errno = __dcpu_errno_location();
    unsafe {
        assert_eq!(iconv_open(c"UTF-7".as_ptr(), c"UTF-8".as_ptr()) as usize, usize::MAX);
        assert_eq!(errno.read(), EINVAL as i32);
        assert_eq!(iconv_open(c"ASCII//UNKNOWN".as_ptr(), c"UTF-8".as_ptr()) as usize, usize::MAX);
        assert_eq!(errno.read(), EINVAL as i32);

        let to_utf8 = iconv_open(c"utf8".as_ptr(), c"ISO-8859-1".as_ptr());
        let to_latin1 = iconv_open(c"LATIN1".as_ptr(), c"UTF-8".as_ptr());
        assert_ne!(to_utf8 as usize, usize::MAX);
        assert_ne!(to_latin1 as usize, usize::MAX);
        let mut output = [0xffu8; 12];
        let input = b"A\xe9\0";
        assert_eq!(convert(to_utf8, input, &mut output[..2]), (usize::MAX, 1, 1));
        assert_eq!(errno.read(), E2BIG as i32);
        assert_eq!(&output[..2], b"A\xff");
        assert_eq!(convert(to_utf8, &input[1..], &mut output[1..]), (0, 2, 3));
        assert_eq!(&output[..4], b"A\xc3\xa9\0");

        assert_eq!(convert(to_latin1, b"x\xe2\x82", &mut output), (usize::MAX, 1, 1));
        assert_eq!(errno.read(), EINVAL as i32);
        assert_eq!(convert(to_latin1, b"x\xe0\x80", &mut output), (usize::MAX, 1, 1));
        assert_eq!(errno.read(), EILSEQ as i32);
        assert_eq!(convert(to_latin1, "é€".as_bytes(), &mut output), (1, 5, 2));
        assert_eq!(&output[..2], b"\xe9?");
        let mut null_input = ptr::null_mut();
        assert_eq!(iconv(to_latin1, &mut null_input, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()), 0);

        assert_eq!(iconv_close(to_utf8), 0);
        assert_eq!(iconv_close(to_utf8), -1);
        assert_eq!(errno.read(), EBADF as i32);
        assert_eq!(iconv(to_utf8, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()), usize::MAX);
        assert_eq!(errno.read(), EBADF as i32);
        assert_eq!(iconv_close(to_latin1), 0);

        let windows = iconv_open(c"UTF-8".as_ptr(), c"windows-1251".as_ptr());
        assert_ne!(windows as usize, usize::MAX);
        assert_eq!(convert(windows, b"A\xa8\x98B", &mut output[..2]), (usize::MAX, 1, 1));
        assert_eq!(errno.read(), E2BIG as i32);
        assert_eq!(convert(windows, b"\xa8\x98B", &mut output), (usize::MAX, 1, 2));
        assert_eq!(errno.read(), EILSEQ as i32);
        assert_eq!(&output[..2], "Ё".as_bytes());
        assert_eq!(iconv_close(windows), 0);

        let dos = iconv_open(c"IBM866".as_ptr(), c"UTF-8".as_ptr());
        assert_ne!(dos as usize, usize::MAX);
        assert_eq!(convert(dos, "Ё😀".as_bytes(), &mut output), (1, 6, 2));
        assert_eq!(&output[..2], b"\xf0?");
        assert_eq!(iconv_close(dos), 0);

        let discard = iconv_open(c"ASCII//NON_IDENTICAL_DISCARD".as_ptr(), c"UTF-8".as_ptr());
        assert_eq!(convert(discard, "é€".as_bytes(), &mut []), (2, 5, 0));
        assert_eq!(convert(discard, b"\xffx", &mut output), (usize::MAX, 0, 0));
        assert_eq!(errno.read(), EILSEQ as i32);
        assert_eq!(iconv_close(discard), 0);

        let ignore = iconv_open(c"ASCII//IGNORE".as_ptr(), c"UTF-8".as_ptr());
        assert_eq!(convert(ignore, b"\xff\xc3\xa9x", &mut output), (1, 4, 1));
        assert_eq!(output[0], b'x');
        assert_eq!(convert(ignore, b"x\xff", &mut output), (usize::MAX, 1, 1));
        assert_eq!(errno.read(), EILSEQ as i32);
        assert_eq!(convert(ignore, b"\xe2\x82", &mut output), (usize::MAX, 0, 0));
        assert_eq!(errno.read(), EINVAL as i32);
        assert_eq!(iconv_close(ignore), 0);

        let translit = iconv_open(c"US-ASCII//TRANSLIT".as_ptr(), c"UTF-8".as_ptr());
        assert_eq!(convert(translit, "€".as_bytes(), &mut output[..2]), (usize::MAX, 0, 0));
        assert_eq!(errno.read(), E2BIG as i32);
        assert_eq!(convert(translit, "é€".as_bytes(), &mut output), (2, 5, 4));
        assert_eq!(&output[..4], b"eEUR");
        assert_eq!(iconv_close(translit), 0);

        let utf32 = iconv_open(c"UTF-8".as_ptr(), c"UTF-32BE".as_ptr());
        let input = b"\0\0\0A\0\x01\xf9\x80";
        assert_eq!(convert(utf32, input, &mut output[..4]), (usize::MAX, 4, 1));
        assert_eq!(errno.read(), E2BIG as i32);
        assert_eq!(convert(utf32, &input[4..7], &mut output[1..]), (usize::MAX, 0, 0));
        assert_eq!(errno.read(), EINVAL as i32);
        assert_eq!(convert(utf32, &input[4..], &mut output[1..]), (0, 4, 4));
        assert_eq!(&output[..5], "A🦀".as_bytes());
        assert_eq!(iconv_close(utf32), 0);

        let stream = iconv_open(c"UTF-16".as_ptr(), c"UTF-32".as_ptr());
        let mark = b"\xff\xfe\0\0";
        assert_eq!(convert(stream, &mark[..3], &mut output), (usize::MAX, 0, 0));
        assert_eq!(errno.read(), EINVAL as i32);
        assert_eq!(convert(stream, mark, &mut output), (0, 4, 0));
        assert_eq!(convert(stream, b"A\0\0\0", &mut output[..3]), (usize::MAX, 0, 0));
        assert_eq!(errno.read(), E2BIG as i32);
        assert_eq!(convert(stream, b"A\0\0\0", &mut output), (0, 4, 4));
        assert_eq!(&output[..4], b"\xfe\xff\0A");
        assert_eq!(convert(stream, b"\xff\xfe\0\0", &mut output), (0, 4, 2));
        assert_eq!(&output[..2], b"\xfe\xff");
        assert_eq!(iconv(stream, ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()), 0);
        assert_eq!(convert(stream, b"\0\0\0B", &mut output), (0, 4, 4));
        assert_eq!(&output[..4], b"\xfe\xff\0B");
        assert_eq!(iconv_close(stream), 0);

        let utf8 = iconv_open(c"UTF-8".as_ptr(), c"UTF-8".as_ptr());
        let source = "😀".as_bytes();
        let mut uninitialized = [MaybeUninit::<u8>::uninit(); 4];
        let mut source_cursor = source.as_ptr().cast::<c_char>().cast_mut();
        let mut target_cursor = uninitialized.as_mut_ptr().cast::<c_char>();
        let (mut remaining, mut capacity) = (source.len(), uninitialized.len());
        assert_eq!(iconv(utf8, &mut source_cursor, &mut remaining, &mut target_cursor, &mut capacity), 0);
        assert_eq!((remaining, capacity), (0, 0));
        assert_eq!(uninitialized.map(|byte| byte.assume_init()), source);
        assert_eq!(iconv_close(utf8), 0);
    }
}

fn installed_widths() {
    let columns = [i32::from(b'A'), i32::from(b'B'), 0x0414, 0];
    unsafe {
        assert_eq!(wcwidth(columns[0]), 1);
        assert!(!setlocale(LC_CTYPE, c"width".as_ptr()).is_null());
        assert_eq!(CStr::from_ptr(setlocale(LC_CTYPE, ptr::null())), c"width");
        assert_eq!(CStr::from_ptr(nl_langinfo(CODESET)), c"UTF-8");
        assert_eq!(wcwidth(columns[0]), 3);
        assert_eq!(wcwidth(columns[1]), 3);
        assert_eq!(wcwidth(columns[2]), 2);
        assert_eq!(wcwidth(0), 0);
        assert_eq!(wcwidth(7), -1);
        assert_eq!(wcswidth(columns.as_ptr(), columns.len()), 8);
        assert!(setlocale(LC_CTYPE, c"corrupt".as_ptr()).is_null());
        assert_eq!(wcwidth(columns[0]), 3);
        let builtin = newlocale(LC_CTYPE_MASK, c"C".as_ptr(), ptr::null_mut());
        assert!(!builtin.is_null());
        assert_eq!(uselocale(builtin), LC_GLOBAL_LOCALE);
        assert_eq!(wcwidth(columns[0]), 1);
        assert_eq!(wcswidth(columns.as_ptr(), columns.len()), -1);
        assert_eq!(uselocale(LC_GLOBAL_LOCALE), builtin);
        freelocale(builtin);
        assert_eq!(wcwidth(columns[0]), 3);
        let installed = newlocale(LC_CTYPE_MASK, c"width".as_ptr(), ptr::null_mut());
        assert!(!installed.is_null());
        assert!(!setlocale(LC_CTYPE, c"C".as_ptr()).is_null());
        assert_eq!(uselocale(installed), LC_GLOBAL_LOCALE);
        assert_eq!(wcwidth(columns[2]), 2);
        assert_eq!(uselocale(LC_GLOBAL_LOCALE), installed);
        freelocale(installed);
        assert_eq!(wcwidth(columns[2]), -1);
        assert!(!setlocale(LC_CTYPE, c"width-cp1251".as_ptr()).is_null());
        assert_eq!(CStr::from_ptr(nl_langinfo(CODESET)), c"WINDOWS-1251");
        assert_eq!(wcwidth(0x2116), 4);
        assert_eq!(wcwidth(columns[2]), 1);
        assert!(!setlocale(LC_CTYPE, c"width-ascii".as_ptr()).is_null());
        assert_eq!(CStr::from_ptr(nl_langinfo(CODESET)), c"ASCII");
        assert_eq!(wcwidth(columns[0]), 5);
        assert_eq!(tolower(i32::from(b'A')), i32::from(b'b'));
        assert_eq!(toupper(i32::from(b'a')), i32::from(b'A'));
        assert_eq!(btowc(0x7f), 0x7f);
        assert_eq!(btowc(0x80), WEOF);
        assert_eq!(wctob(0x80), -1);
        let mut state = MbState::default();
        let mut wc = 0;
        assert_eq!(mbrtowc(&mut wc, c"\x7f".as_ptr(), 1, &mut state), 1);
        assert_eq!(wc, 0x7f);
        assert_eq!(mbrtowc(&mut wc, c"\x80".as_ptr(), 1, &mut state), usize::MAX);
        assert_eq!(__dcpu_errno_location().read(), EILSEQ as i32);
        let mut byte = b'?' as c_char;
        assert_eq!(wcrtomb(&mut byte, 0x80, &mut state), usize::MAX);
        assert_eq!(__dcpu_errno_location().read(), EILSEQ as i32);
        assert_eq!(byte, b'?' as c_char);
        let selected = setlocale(LC_ALL, c"C.ASCII".as_ptr());
        assert!(!selected.is_null());
        assert_eq!(CStr::from_ptr(selected), c"C.ASCII");
        assert_eq!(wcwidth(columns[0]), 1);
        assert_eq!(btowc(0x80), WEOF);
        assert!(!setlocale(LC_ALL, c"C".as_ptr()).is_null());
        assert_eq!(btowc(0x80), 0x80);
        let compiled = newlocale(LC_CTYPE_MASK, c"classes".as_ptr(), ptr::null_mut());
        assert!(!compiled.is_null());
        assert_eq!(isalpha_l(0xc1, compiled), 1);
        assert_eq!(isupper_l(0xc1, compiled), 1);
        assert_eq!(isalpha_l(0xa8, compiled), 0);
        assert_eq!(isblank_l(0xa0, compiled), 1);
        assert_eq!(isspace_l(0xa0, compiled), 1);
        assert_eq!(iswalpha_l(0x0411, compiled), 1);
        assert_eq!(iswctype_l(0x0412, wctype_l(c"graph".as_ptr(), compiled), compiled), 1);
        assert_eq!(iswctype_l(0x0401, wctype_l(c"alpha".as_ptr(), compiled), compiled), 0);
        let cyrillic = wctype_l(c"CyrTest".as_ptr(), compiled);
        let empty = wctype_l(c"Empty".as_ptr(), compiled);
        assert_ne!(cyrillic, 0);
        assert_ne!(empty, 0);
        assert_eq!(wctype(c"CyrTest".as_ptr()), 0);
        assert_eq!(iswctype_l(0x0411, cyrillic, compiled), 1);
        assert_eq!(iswctype_l(0x0401, cyrillic, compiled), 0);
        assert_eq!(iswctype_l(0x0411, empty, compiled), 0);
        assert_eq!(toupper_l(0xe0, compiled), 0xc1);
        assert_eq!(tolower_l(0xc1, compiled), 0xe0);
        assert_eq!(towupper_l(0x0430, compiled), 0x0411);
        assert_eq!(towlower_l(0x0411, compiled), 0x0430);
        assert_eq!(towctrans_l(0x0430, wctrans_l(c"toupper".as_ptr(), compiled), compiled), 0x0411);
        assert_eq!(strcasecmp_l(c"\xc1".as_ptr(), c"\xe0".as_ptr(), compiled), 0);
        assert_eq!(wcscasecmp_l([0x0411, 0].as_ptr(), [0x0430, 0].as_ptr(), compiled), 0);
        assert_eq!(uselocale(compiled), LC_GLOBAL_LOCALE);
        assert_eq!(iswctype(0x0411, wctype(c"CyrTest".as_ptr())), 1);
        assert_eq!(fnmatch(c"[[:CyrTest:]]".as_ptr(), c"\xc1".as_ptr(), 0), 0);
        assert_ne!(fnmatch(c"[[:Empty:]]".as_ptr(), c"\xc1".as_ptr(), 0), 0);
        for flags in [REG_EXTENDED, REG_EXTENDED | REG_NOSUB] {
            let mut regex = core::mem::MaybeUninit::<RegexResult>::uninit();
            assert_eq!(regcomp(regex.as_mut_ptr(), c"^[[:CyrTest:]]$".as_ptr(), flags), 0);
            assert_eq!(regexec(regex.as_ptr(), c"\xc1".as_ptr(), 0, ptr::null_mut(), 0), 0);
            assert_eq!(regexec(regex.as_ptr(), c"A".as_ptr(), 0, ptr::null_mut(), 0), REG_NOMATCH);
            regfree(regex.as_mut_ptr());
        }
        assert_eq!(strcasecmp(c"\xc1".as_ptr(), c"\xe0".as_ptr()), 0);
        assert_ne!(strcasecmp(c"\xc0".as_ptr(), c"\xe0".as_ptr()), 0);
        assert_ne!(strcasecmp(c"A".as_ptr(), c"a".as_ptr()), 0);
        assert_eq!(wcscasecmp([0x0411, 0].as_ptr(), [0x0430, 0].as_ptr()), 0);
        assert_eq!(towctrans(WEOF, wctrans(c"tolower".as_ptr())), WEOF);
        assert_eq!(isalpha(0xc1), 1);
        assert_eq!(iswalpha(0x0411), 1);
        assert_eq!(isalnum(0xc1), 1);
        assert_eq!(ispunct(i32::from(b'?')), 0);
        assert_eq!(iswpunct(u32::from(b'?')), 0);
        assert_eq!(wcwidth(0x0412), 4);
        assert_eq!(wcwidth(0x0411), 2);
        assert_eq!(wcwidth(0x0401), -1);
        assert_eq!(uselocale(LC_GLOBAL_LOCALE), compiled);
        freelocale(compiled);
        assert!(!setlocale(LC_CTYPE, c"classes-copy".as_ptr()).is_null());
        assert_eq!(isalpha(i32::from(b'A')), 1);
        assert_eq!(iswalpha(0x0411), 0);
        assert_eq!(towlower(0x0411), 0x0411);
        assert_eq!(towlower(u32::from(b'A')), u32::from(b'a'));
        assert!(setlocale(LC_CTYPE, c"bad-case".as_ptr()).is_null());
        assert_eq!(towlower(0x0411), 0x0411);
        assert!(!setlocale(LC_CTYPE, c"readonly".as_ptr()).is_null());
        assert_eq!(iswupper(0x0411), 1);
        assert_eq!(towlower(0x0411), 0x0431);
    }
}

fn copied_builtin_ctype() {
    unsafe {
        let utf8 = newlocale(LC_CTYPE_MASK, c"builtin-ctype".as_ptr(), ptr::null_mut());
        assert!(!utf8.is_null());
        assert_eq!(CStr::from_ptr(nl_langinfo_l(CODESET, utf8)), c"UTF-8");
        assert_eq!(iswalpha_l(0x0416, utf8), 1);
        assert_eq!(towlower_l(0x0416, utf8), 0x0436);
        let previous = uselocale(utf8);
        assert_eq!(wcwidth(0x0301), 0);
        assert_eq!(wcwidth(0x4e00), 2);
        assert_eq!(uselocale(previous), utf8);
        freelocale(utf8);

        let cp1251 = newlocale(LC_CTYPE_MASK, c"builtin-cp1251".as_ptr(), ptr::null_mut());
        assert!(!cp1251.is_null());
        assert_eq!(CStr::from_ptr(nl_langinfo_l(CODESET, cp1251)), c"WINDOWS-1251");
        assert_eq!(islower_l(0xe0, cp1251), 1);
        assert_eq!(toupper_l(0xe0, cp1251), 0xc0);
        freelocale(cp1251);
    }
}

fn run() -> i32 {
    if !unsafe { getenv(c"CHECK_BUILTIN_CTYPE".as_ptr()) }.is_null() {
        copied_builtin_ctype();
        dcpu32_user::write(1, b"built-in character types ok\n").unwrap();
        return 0;
    }
    if !unsafe { getenv(c"CHECK_LOCALE_WIDTH".as_ptr()) }.is_null() {
        installed_widths();
        dcpu32_user::write(1, b"locale widths ok\n").unwrap();
        return 0;
    }
    pathname_components();
    max_integer_operations();
    radix64_conversions();
    floating_conversions();
    copies_and_searches();
    character_types_and_locale();
    wide_character_types();
    multibyte_conversions();
    iconv_conversions();
    wide_string_operations();
    wide_integer_conversions();
    regex_syntax();
    regex_matches();
    regex_c_abi();
    option_arguments();
    bytes_and_tokenization();
    page_boundary();
    errors();
    dcpu32_user::write(1, b"C strings ok\n").unwrap();
    0
}
