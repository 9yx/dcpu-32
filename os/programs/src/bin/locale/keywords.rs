//! Map POSIX locale keywords to values exported by the guest libc.
use core::ffi::{CStr, c_char, c_int};
use dcpu32_user::ffi::{
    ABALTMON_1, ALTMON_1, ABDAY_1, ABMON_1, ALT_DIGITS, AM_STR, CODESET, DAY_1, D_FMT, D_T_FMT, LC_COLLATE, LC_CTYPE, LC_MESSAGES,
    ERA, ERA_D_FMT, ERA_D_T_FMT, ERA_T_FMT, LC_MONETARY, LC_NUMERIC, LC_TIME, Lconv, MON_1, NOEXPR, T_FMT, T_FMT_AMPM, YESEXPR, nl_langinfo,
};

pub(super) struct Category {
    pub name: &'static [u8],
    pub id: c_int,
    pub keywords: &'static [Keyword],
}

pub(super) struct Keyword {
    pub name: &'static [u8],
    pub kind: Kind,
}

pub(super) enum Kind {
    Text(c_int),
    TextList(c_int, c_int),
    DelimitedText(c_int),
    Convention(fn(&Lconv) -> *const c_char),
    Grouping(fn(&Lconv) -> *const c_char),
    Number(fn(&Lconv) -> c_char),
}

macro_rules! keyword {
    ($field:ident, $kind:ident) => {
        Keyword { name: stringify!($field).as_bytes(), kind: Kind::$kind(|locale| locale.$field) }
    };
    ($name:literal, $kind:ident $(, $arg:expr)*) => {
        Keyword { name: $name, kind: Kind::$kind $( ($arg) )* }
    };
}

pub(super) const CATEGORIES: &[Category] = &[
    Category { name: b"LC_CTYPE", id: LC_CTYPE, keywords: &[keyword!(b"charmap", Text, CODESET)] },
    Category { name: b"LC_COLLATE", id: LC_COLLATE, keywords: &[] },
    Category {
        name: b"LC_TIME",
        id: LC_TIME,
        keywords: &[
            Keyword { name: b"abday", kind: Kind::TextList(ABDAY_1, 7) },
            Keyword { name: b"day", kind: Kind::TextList(DAY_1, 7) },
            Keyword { name: b"abmon", kind: Kind::TextList(ABMON_1, 12) },
            Keyword { name: b"mon", kind: Kind::TextList(MON_1, 12) },
            Keyword { name: b"am_pm", kind: Kind::TextList(AM_STR, 2) },
            keyword!(b"d_t_fmt", Text, D_T_FMT),
            keyword!(b"d_fmt", Text, D_FMT),
            keyword!(b"t_fmt", Text, T_FMT),
            keyword!(b"t_fmt_ampm", Text, T_FMT_AMPM),
            keyword!(b"era", DelimitedText, ERA),
            keyword!(b"era_d_fmt", Text, ERA_D_FMT),
            keyword!(b"era_t_fmt", Text, ERA_T_FMT),
            keyword!(b"era_d_t_fmt", Text, ERA_D_T_FMT),
            keyword!(b"alt_digits", DelimitedText, ALT_DIGITS),
            Keyword { name: b"ab_alt_mon", kind: Kind::TextList(ABALTMON_1, 12) },
            Keyword { name: b"alt_mon", kind: Kind::TextList(ALTMON_1, 12) },
        ],
    },
    Category {
        name: b"LC_NUMERIC",
        id: LC_NUMERIC,
        keywords: &[
            keyword!(decimal_point, Convention),
            keyword!(thousands_sep, Convention),
            keyword!(grouping, Grouping),
        ],
    },
    Category {
        name: b"LC_MONETARY",
        id: LC_MONETARY,
        keywords: &[
            keyword!(int_curr_symbol, Convention),
            keyword!(currency_symbol, Convention),
            keyword!(mon_decimal_point, Convention),
            keyword!(mon_thousands_sep, Convention),
            keyword!(mon_grouping, Grouping),
            keyword!(positive_sign, Convention),
            keyword!(negative_sign, Convention),
            keyword!(int_frac_digits, Number),
            keyword!(frac_digits, Number),
            keyword!(p_cs_precedes, Number),
            keyword!(p_sep_by_space, Number),
            keyword!(n_cs_precedes, Number),
            keyword!(n_sep_by_space, Number),
            keyword!(p_sign_posn, Number),
            keyword!(n_sign_posn, Number),
            keyword!(int_p_cs_precedes, Number),
            keyword!(int_p_sep_by_space, Number),
            keyword!(int_n_cs_precedes, Number),
            keyword!(int_n_sep_by_space, Number),
            keyword!(int_p_sign_posn, Number),
            keyword!(int_n_sign_posn, Number),
        ],
    },
    Category {
        name: b"LC_MESSAGES",
        id: LC_MESSAGES,
        keywords: &[keyword!(b"yesexpr", Text, YESEXPR), keyword!(b"noexpr", Text, NOEXPR)],
    },
];

pub(super) fn langinfo(item: c_int) -> &'static [u8] {
    // All items in this table refer to immutable libc storage.
    unsafe { CStr::from_ptr(nl_langinfo(item)) }.to_bytes()
}
