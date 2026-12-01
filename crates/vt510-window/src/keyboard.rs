use dcpu32_vt510::{Key, Terminal};
use sdl3::keyboard::{Keycode, Mod, Scancode};

// Physical keypad location is significant even when Num Lock changes the
// translated symbol. The terminal model chooses numeric vs application output.
fn keypad(scan: Scancode) -> Option<Key> {
    use Scancode::*;
    Some(match scan {
        NumLockClear => Key::Pf(1),
        KpDivide => Key::Pf(2),
        KpMultiply => Key::Pf(3),
        KpMinus => Key::Pf(4),
        Kp0 => Key::Keypad('0'),
        Kp1 => Key::Keypad('1'),
        Kp2 => Key::Keypad('2'),
        Kp3 => Key::Keypad('3'),
        Kp4 => Key::Keypad('4'),
        Kp5 => Key::Keypad('5'),
        Kp6 => Key::Keypad('6'),
        Kp7 => Key::Keypad('7'),
        Kp8 => Key::Keypad('8'),
        Kp9 => Key::Keypad('9'),
        KpPeriod => Key::Keypad('.'),
        KpPlus => Key::Keypad('+'),
        KpEnter => Key::Keypad('\r'),
        _ => return None,
    })
}

fn special(k: Keycode) -> Option<Key> {
    use Keycode::*;
    Some(match k {
        Up => Key::Up,
        Down => Key::Down,
        Left => Key::Left,
        Right => Key::Right,
        Return => Key::Return,
        Pause => Key::Break,
        Backspace => Key::Backspace,
        Tab => Key::Tab,
        Escape => Key::Escape,
        Delete => Key::Delete,
        Insert => Key::Insert,
        Home => Key::Home,
        End => Key::End,
        PageUp => Key::PageUp,
        PageDown => Key::PageDown,
        _ if (F1 as u32..=F12 as u32).contains(&(k as u32)) => {
            Key::Function((k as u32 - F1 as u32 + 1) as u8)
        }
        _ if (F13 as u32..=F20 as u32).contains(&(k as u32)) => {
            Key::Function((k as u32 - F13 as u32 + 13) as u8)
        }
        _ => return None,
    })
}

/// None delegates plain characters, dead keys and IME composition to SDL
/// TextInput. Some means the corresponding text event must not be sent twice.
pub(crate) fn keydown(
    terminal: &Terminal,
    sc: Option<Scancode>,
    kc: Option<Keycode>,
    mods: Mod,
) -> Option<Vec<u8>> {
    let shift = mods.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let altgr = mods.intersects(Mod::MODEMOD);
    let alt = !altgr && mods.intersects(Mod::LALTMOD | Mod::RALTMOD);
    let ctrl = !altgr && mods.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    let key = sc
        .and_then(keypad)
        .or_else(|| kc.and_then(special))
        .or_else(|| {
            if !ctrl && !alt {
                return None;
            }
            let translated = sc
                .and_then(|s| {
                    Keycode::from_scancode(s, sdl3::sys::keycode::SDL_Keymod(mods.bits()), false)
                })
                .or(kc)?;
            let mut ch = char::from_u32(translated as u32).filter(|ch| !ch.is_control())?;
            if ch.is_ascii_alphabetic() && (shift ^ mods.contains(Mod::CAPSMOD)) {
                ch = ch.to_ascii_uppercase();
            }
            Some(Key::Character(ch))
        })?;
    Some(terminal.encode_modified_key(key, shift, alt, ctrl))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keypad_uses_terminal_modes_and_special_keys_keep_modifiers() {
        let mut t = Terminal::default();
        assert_eq!(
            keydown(&t, Some(Scancode::KpDivide), None, Mod::NOMOD),
            Some(b"\x1bOQ".to_vec())
        );
        t.feed(b"\x1b=");
        assert_eq!(
            keydown(&t, Some(Scancode::Kp5), None, Mod::NOMOD),
            Some(b"\x1bOu".to_vec())
        );
        assert_eq!(
            keydown(&t, None, Some(Keycode::Tab), Mod::LSHIFTMOD),
            Some(b"\x1b[Z".to_vec())
        );
        assert_eq!(keydown(&t, None, Some(Keycode::A), Mod::NOMOD), None);
        assert_eq!(
            keydown(&t, None, Some(Keycode::C), Mod::LCTRLMOD),
            Some(vec![3])
        );
    }
}
