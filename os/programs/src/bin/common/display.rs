//! Decode display characters using the process LC_CTYPE.

use dcpu32_programs::tabs::Character;
use dcpu32_user::ffi::{__dcpu_mb_cur_max, btowc, iswblank, mbrtowc, select_environment_ctype, wcwidth, MbState};

pub fn from_environment(columns: bool, blanks: bool) -> impl Fn(&[u8]) -> Option<Character> {
    let _ = unsafe { select_environment_ctype() };
    let multibyte = __dcpu_mb_cur_max() > 1;
    let classify = move |value: u32, bytes: usize| Character {
        bytes,
        columns: if columns { usize::try_from(wcwidth(value as i32)).unwrap_or(1) } else { 0 },
        blank: blanks && iswblank(value) != 0,
    };
    let single_byte = core::array::from_fn::<_, 256, _>(|byte| classify(btowc(byte as i32), 1));
    move |input: &[u8]| {
        let byte = input[0];
        if !multibyte || byte.is_ascii() {
            return Some(single_byte[usize::from(byte)]);
        }
        let mut value = 0;
        let mut state = MbState::default();
        let width = unsafe { mbrtowc(&mut value, input.as_ptr().cast(), input.len(), &mut state) };
        match width {
            n if n == usize::MAX - 1 => None,
            usize::MAX => Some(Character::UNDECODED),
            width => Some(classify(value as u32, width)),
        }
    }
}
