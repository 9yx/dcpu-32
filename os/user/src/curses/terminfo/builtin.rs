//! Built-in terminal strings include the trailing NUL used by Curses.
pub(super) fn vt510(code: &[u8]) -> Option<&'static [u8]> {
    Some(match code {
        b"bel" => b"\x07\0",
        b"cr" => b"\r\0",
        b"clear" => b"\x1b[H\x1b[2J\0",
        b"is2" => b"\x1b[!p\x1b[?7h\0",
        b"rs2" => b"\x1b[!p\x1b[?7h\x1b[H\x1b[2J\0",
        b"cup" => b"\x1b[%i%p1%d;%p2%dH\0",
        b"el" => b"\x1b[K\0",
        b"home" => b"\x1b[H\0",
        b"hpa" => b"\x1b[%i%p1%dG\0",
        b"civis" => b"\x1b[?25l\0",
        b"cnorm" => b"\x1b[?25h\0",
        b"smkx" => b"\x1b[?1h\x1b=\0",
        b"rmkx" => b"\x1b[?1l\x1b>\0",
        b"sgr0" => b"\x1b[0m\0",
        b"bold" => b"\x1b[1m\0",
        b"rev" => b"\x1b[7m\0",
        b"smul" => b"\x1b[4m\0",
        b"rmul" => b"\x1b[24m\0",
        b"kcuu1" => b"\x1bOA\0",
        b"kcud1" => b"\x1bOB\0",
        b"kcuf1" => b"\x1bOC\0",
        b"kcub1" => b"\x1bOD\0",
        b"khome" => b"\x1b[1~\0",
        b"kich1" => b"\x1b[2~\0",
        b"kdch1" => b"\x1b[3~\0",
        b"kend" => b"\x1b[4~\0",
        b"kpp" => b"\x1b[5~\0",
        b"knp" => b"\x1b[6~\0",
        _ => return None,
    })
}

#[cfg(any(test, target_arch = "aarch64"))]
pub enum Terminal {
    Tablet,
    Vt510,
    Dumb,
}

#[cfg(any(test, target_arch = "aarch64"))]
impl Terminal {
    pub fn open(name: &[u8]) -> Result<Self, ()> {
        match name {
            b"tablet" => Ok(Self::Tablet),
            b"vt510" | b"xterm" | b"xterm-256color" => Ok(Self::Vt510),
            b"dumb" => Ok(Self::Dumb),
            _ => Err(()),
        }
    }

    pub fn capability(&self, code: &[u8]) -> Option<&'static [u8]> {
        match self {
            Self::Vt510 => vt510(code)?.strip_suffix(&[0]),
            Self::Dumb => (code == b"cr").then_some(b"\r"),
            // Screen::scroll keeps 12 text rows, or five alongside GPI.
            // Only line feeds scroll the history without touching status rows.
            Self::Tablet => match code {
                b"clear" | b"rs2" => Some(&[b'\n'; 12]),
                b"is2" | b"cr" => Some(b"\r"),
                _ => None,
            },
        }
    }

    pub fn emit(&self, code: &[u8], _: u32, mut write: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
        self.capability(code).map_or(Ok(()), |bytes| write(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::Terminal;

    #[test]
    fn builtins_emit_only_the_selected_terminal_protocol() {
        for (name, expected) in [
            (b"tablet".as_slice(), &[b'\n'; 12] as &[u8]),
            (b"xterm", b"\x1b[H\x1b[2J"),
            (b"dumb", b""),
        ] {
            let mut emitted = false;
            Terminal::open(name).unwrap().emit(b"clear", 1, |bytes| {
                assert_eq!(bytes, expected);
                emitted = true;
                Ok(())
            }).unwrap();
            assert_eq!(emitted, !expected.is_empty());
        }
        assert!(Terminal::open(b"unknown").is_err());
    }
}
