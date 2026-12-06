//! Decode display characters using the process LC_CTYPE.

use dcpu32_programs::tabs::Character;
use dcpu32_user::ffi::{__dcpu_mb_cur_max, btowc, iswblank, mbrtowc, select_environment_ctype, wcwidth, MbState, WEOF};

pub fn from_environment(columns: bool, blanks: bool) -> impl Fn(&[u8]) -> Option<Character> {
    let classify = move |value: u32, bytes: usize| Character {
        bytes,
        columns: if columns { usize::try_from(wcwidth(value as i32)).unwrap_or(1) } else { 0 },
        blank: blanks && iswblank(value) != 0,
    };
    decode_from_environment(classify, Character::UNDECODED)
}

pub fn decode_from_environment<T: Copy>(
    classify: impl Fn(u32, usize) -> T, undecoded: T,
) -> impl Fn(&[u8]) -> Option<T> {
    let _ = unsafe { select_environment_ctype() };
    let multibyte = __dcpu_mb_cur_max() > 1;
    let single_byte = core::array::from_fn::<_, 256, _>(|byte| classify(btowc(byte as i32), 1));
    move |input: &[u8]| {
        let byte = input[0];
        if !multibyte || byte.is_ascii() {
            return Some(single_byte[usize::from(byte)]);
        }
        let (value, width) = wide_character(input)?;
        Some(if value == WEOF { undecoded } else { classify(value, width) })
    }
}

pub fn wide_character(input: &[u8]) -> Option<(u32, usize)> {
    let mut value = 0;
    let mut state = MbState::default();
    let width = unsafe { mbrtowc(&mut value, input.as_ptr().cast(), input.len(), &mut state) };
    match width {
        n if n == usize::MAX - 1 => None,
        usize::MAX => Some((WEOF, 1)),
        width => Some((value as u32, width.max(1))),
    }
}
