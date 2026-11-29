//! Composition of the shared serial terminal and the selected display adapter.
use dcpu32::board::Board;
use dcpu32_vt510::Terminal;
use dcpu32_vt510_tty::Tty;
use std::{
    io,
    time::{Duration, Instant},
};

const FRAME: Duration = Duration::from_millis(16);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Display {
    Tty,
    Sdl,
}

enum Frontend {
    Tty(Tty),
    #[cfg(feature = "sdl3")]
    Sdl(dcpu32_vt510_window::Window),
}
impl Frontend {
    fn poll(&mut self, terminal: &Terminal) -> Result<(bool, Vec<u8>), String> {
        match self {
            Self::Tty(t) => t.poll(terminal),
            #[cfg(feature = "sdl3")]
            Self::Sdl(w) => w.poll(terminal),
        }
    }
    fn draw(&mut self, terminal: &Terminal) -> Result<(), String> {
        match self {
            Self::Tty(t) => t.draw(terminal),
            #[cfg(feature = "sdl3")]
            Self::Sdl(w) => w.draw(terminal),
        }
    }
}

pub(crate) struct Session {
    frontend: Frontend,
    terminal: Terminal,
    next_frame: Instant,
}

impl Session {
    pub(crate) fn open(display: Display) -> Result<Self, String> {
        let frontend = match display {
            Display::Tty => Frontend::Tty(Tty::open()?),
            #[cfg(feature = "sdl3")]
            Display::Sdl => Frontend::Sdl(dcpu32_vt510_window::Window::open()?),
            #[cfg(not(feature = "sdl3"))]
            Display::Sdl => {
                return Err("--sdl3 requires rebuilding dcpu32 with --features sdl3".into())
            }
        };
        Ok(Self {
            frontend,
            terminal: Terminal::default(),
            next_frame: Instant::now(),
        })
    }

    pub(crate) fn write(&mut self, bytes: &[u8], board: &mut Board) {
        for reply in self.terminal.feed(bytes) {
            board.receive(reply);
        }
    }

    pub(crate) fn poll(&mut self, board: &mut Board) -> io::Result<bool> {
        let now = Instant::now();
        if now < self.next_frame {
            return Ok(true);
        }
        self.next_frame = now + FRAME;
        let (open, keys) = self
            .frontend
            .poll(&self.terminal)
            .map_err(io::Error::other)?;
        if open {
            for byte in keys {
                board.receive(byte);
            }
            self.frontend
                .draw(&self.terminal)
                .map_err(io::Error::other)?;
        }
        Ok(open)
    }

    /// HALT freezes the display. Enter also dismisses the terminal presentation.
    pub(crate) fn show_final(&mut self) -> Result<(), String> {
        self.frontend.draw(&self.terminal)?;
        loop {
            let (open, keys) = self.frontend.poll(&self.terminal)?;
            if !open || (matches!(self.frontend, Frontend::Tty(_)) && keys.contains(&13)) {
                break;
            }
            self.frontend.draw(&self.terminal)?;
            std::thread::sleep(FRAME);
        }
        Ok(())
    }
}
