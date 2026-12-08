#![no_std]
#![no_main]

use core::{ffi::{c_char, CStr}, ptr};
use dcpu32_programs::{io::write_all, startup::Startup};
use dcpu32_user::signal::{SIGPIPE, SigInfo};
use dcpu32_user::{exit, fork, waitpid};
use dcpu32_user::ffi::{
    __dcpu_errno_location, bind_textdomain_codeset, bindtextdomain, dcgettext, dgettext_l,
    duplocale, freelocale, getlocalename_l, gettext, ngettext, ngettext_l, newlocale,
    perror, psiginfo, psignal, setenv, setlocale, strerror, strerror_l, strerror_r,
    strsignal, textdomain, unsetenv, uselocale, LC_ALL, LC_CTYPE, LC_GLOBAL_LOCALE,
    LC_MESSAGES, LC_MESSAGES_MASK,
};

dcpu32_programs::entry!(run; allocator);

fn check(pointer: *const c_char, expected: &[u8]) {
    assert!(!pointer.is_null());
    assert_eq!(unsafe { CStr::from_ptr(pointer) }.to_bytes(), expected);
}

fn run(_: &Startup<'_>) -> i32 {
    unsafe {
        check(bindtextdomain(c"app".as_ptr(), c"/tmp/locales".as_ptr()), b"/tmp/locales");
        check(textdomain(c"app".as_ptr()), b"app");
        check(gettext(c"hello".as_ptr()), b"hello");
        check(setlocale(LC_MESSAGES, c"fr".as_ptr()), b"fr");
        let missing = dcpu32_user::ENOENT as i32;
        let errno = __dcpu_errno_location();
        errno.write(123);
        let error = strerror(missing);
        check(error, b"Entr\xe9e introuvable");
        assert_eq!(errno.read(), 123);
        let mut output = [0; 48];
        assert_eq!(strerror_r(missing, output.as_mut_ptr(), output.len()), 0);
        check(output.as_ptr(), b"Entr\xe9e introuvable");
        assert_eq!(strerror_r(missing, output.as_mut_ptr(), 5), dcpu32_user::ERANGE as i32);
        check(output.as_ptr(), b"Entr");
        assert_eq!(errno.read(), 123);
        errno.write(missing);
        perror(c"catalog".as_ptr());
        assert_eq!(errno.read(), missing);

        let signal = strsignal(SIGPIPE);
        check(signal, b"Tube bris\xe9");
        psignal(SIGPIPE, c"psignal".as_ptr());
        let info = SigInfo { si_signo: SIGPIPE, ..SigInfo::EMPTY };
        psiginfo(&info, c"psiginfo".as_ptr());
        assert_eq!(errno.read(), missing);

        check(gettext(c"hello".as_ptr()), b"bonjour");
        check(gettext(c"coffee".as_ptr()), b"caf\xe9");
        check(bind_textdomain_codeset(c"app".as_ptr(), c"UTF-8".as_ptr()), b"UTF-8");
        let retained = gettext(c"coffee".as_ptr());
        check(retained, b"caf\xc3\xa9");
        check(ngettext(c"apple".as_ptr(), c"apples".as_ptr(), 1), b"une pomme");
        check(ngettext(c"apple".as_ptr(), c"apples".as_ptr(), 2), b"deux pommes");
        check(ngettext(c"apple".as_ptr(), c"apples".as_ptr(), 4), b"des pommes");
        check(ngettext(c"apple".as_ptr(), c"apples".as_ptr(), 0), b"des pommes");
        check(retained, b"caf\xc3\xa9");
        let child = fork().unwrap();
        if child == 0 {
            check(gettext(c"hello".as_ptr()), b"bonjour");
            exit(0);
        }
        assert_eq!(waitpid(child, 0), Ok((child, 0)));

        errno.write(123);
        check(gettext(c"untranslated".as_ptr()), b"untranslated");
        assert_eq!(errno.read(), 123);
        check(dcgettext(c"app".as_ptr(), c"hello".as_ptr(), LC_CTYPE), b"hello");

        let copy = duplocale(LC_GLOBAL_LOCALE);
        assert!(!copy.is_null());
        check(getlocalename_l(LC_MESSAGES, copy), b"fr");
        check(setlocale(LC_MESSAGES, c"es".as_ptr()), b"es");
        check(strerror(missing), b"No such file or directory");
        check(strsignal(SIGPIPE), b"Broken pipe");
        check(signal, b"Tube bris\xe9");
        check(strerror_l(missing, copy), b"Entr\xe9e introuvable");
        check(error, b"Entr\xe9e introuvable");
        assert_eq!(errno.read(), 123);
        check(gettext(c"hello".as_ptr()), b"hello");
        check(dgettext_l(c"app".as_ptr(), c"hello".as_ptr(), copy), b"bonjour");
        check(ngettext_l(c"apple".as_ptr(), c"apples".as_ptr(), 2, copy), b"deux pommes");
        let alternate = newlocale(LC_MESSAGES_MASK, c"it".as_ptr(), ptr::null_mut());
        assert!(!alternate.is_null());
        assert_eq!(uselocale(alternate), LC_GLOBAL_LOCALE);
        check(gettext(c"hello".as_ptr()), b"ciao");
        check(strerror(missing), b"No such file or directory");
        assert_eq!(uselocale(copy), alternate);
        check(strerror(missing), b"Entr\xe9e introuvable");
        check(strsignal(SIGPIPE), b"Tube bris\xe9");
        assert_eq!(uselocale(alternate), copy);
        assert_eq!(uselocale(LC_GLOBAL_LOCALE), alternate);
        freelocale(alternate);
        freelocale(copy);

        assert_eq!(setenv(c"LANGUAGE".as_ptr(), c"missing:it:fr".as_ptr(), 1), 0);
        check(gettext(c"hello".as_ptr()), b"ciao");
        assert_eq!(unsetenv(c"LANGUAGE".as_ptr()), 0);

        assert_eq!(setenv(c"NLSPATH".as_ptr(), c"/broken:/tmp/locales/fr/LC_MESSAGES/%N.mo".as_ptr(), 1), 0);
        check(gettext(c"hello".as_ptr()), b"bonjour");
        assert_eq!(setenv(c"NLSPATH".as_ptr(), c"/big.mo".as_ptr(), 1), 0);
        check(gettext(c"hello".as_ptr()), b"salut");
        assert_eq!(unsetenv(c"NLSPATH".as_ptr()), 0);
        check(bindtextdomain(c"app".as_ptr(), ptr::null()), b"/tmp/locales");
        check(bind_textdomain_codeset(c"app".as_ptr(), ptr::null()), b"UTF-8");
        check(textdomain(c"".as_ptr()), b"messages");
        check(textdomain(ptr::null()), b"messages");
        check(setlocale(LC_ALL, c"C".as_ptr()), b"C");
        check(gettext(c"hello".as_ptr()), b"hello");
    }
    write_all(1, b"gettext probe passed\n").unwrap();
    0
}
