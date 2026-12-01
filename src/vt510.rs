//! Composition of the shared serial terminal and the selected display adapter.
use dcpu32::board::Board;
use dcpu32_vt510::Terminal;
use dcpu32_vt510_tty::Tty;
use std::{
    collections::VecDeque,
    io,
    time::{Duration, Instant},
};

const FRAME: Duration = Duration::from_millis(16);
const INPUT_BACKLOG: usize = 4096;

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
    input: SerialInput,
    next_frame: Instant,
}

#[derive(Default)]
struct SerialInput {
    pending: VecDeque<u8>,
}

impl SerialInput {
    fn pump(&mut self, board: &mut Board) {
        while let Some(&next) = self.pending.front() {
            if !board.try_receive(next) {
                break;
            }
            self.pending.pop_front();
        }
    }

    fn send(&mut self, bytes: impl IntoIterator<Item = u8>, board: &mut Board) {
        self.pump(board);
        for byte in bytes {
            if self.pending.is_empty() && board.try_receive(byte) {
                continue;
            }
            if self.pending.len() < INPUT_BACKLOG {
                self.pending.push_back(byte);
            } else {
                // Both queues are full. Preserve the board's RX overrun.
                board.receive(byte);
            }
        }
    }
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
        let mut terminal = Terminal::default();
        if std::env::var("DCPU32_VT510_SHOW_CONTROLS").as_deref() == Ok("1") {
            terminal.show_controls();
        }
        Ok(Self {
            frontend,
            terminal,
            input: SerialInput::default(),
            next_frame: Instant::now(),
        })
    }

    pub(crate) fn write(&mut self, bytes: &[u8], board: &mut Board) {
        self.input.send(self.terminal.feed(bytes), board);
    }

    pub(crate) fn poll(&mut self, board: &mut Board) -> io::Result<bool> {
        self.input.pump(board);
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
            self.input.send(keys, board);
            self.frontend
                .draw(&self.terminal)
                .map_err(io::Error::other)?;
        }
        Ok(open)
    }

    /// HALT freezes the display. Enter also dismisses the terminal presentation.
    pub(crate) fn show_final(&mut self) -> Result<(), String> {
        self.terminal.finish_control_display();
        self.frontend.draw(&self.terminal)?;
        loop {
            let open = match &mut self.frontend {
                Frontend::Tty(tty) => tty.poll_final(&self.terminal)?,
                #[cfg(feature = "sdl3")]
                Frontend::Sdl(window) => window.poll(&self.terminal)?.0,
            };
            if !open {
                break;
            }
            self.frontend.draw(&self.terminal)?;
            std::thread::sleep(FRAME);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32::{board::UART, ports::{Bus, Mode, Width}};

    #[test]
    fn guest_reads_binary_answerback_across_fifo_refills() {
        use dcpu32::{
            assembler::{assemble, assemble_at},
            cpu::RunState,
            user::{executable, load, PROGRAM_BASE},
        };

        // Include NUL and high bytes so the guest must read by length.
        let message: Vec<u8> = (0..30u8).map(|i| i.wrapping_mul(17)).collect();
        let hex: String = message.iter().map(|b| format!("{b:02x}")).collect();
        let command = format!("\x1bP1v{hex}\x1b\\{}", "\x05".repeat(9));
        let script = command.bytes().map(|b| b.to_string()).collect::<Vec<_>>().join(",");
        let guest = format!(r#"
            LA I, script
            LI J, {length}
        send:
            LDBU B,[I]
            LI EX,1
            SYS
            ADDI I,I,1
            ADDI J,J,-1
            BNE J,ZERO,send
            LI J,270
        echo:
            LI EX,2
            SYS
            LI EX,1
            SYS
            ADDI J,J,-1
            BNE J,ZERO,echo
            LI EX,0
            SYS
        script: .byte {script}
        "#, length = command.len());
        let elf = executable(&assemble_at(&guest, PROGRAM_BASE).unwrap()).unwrap();
        let handler = assemble(include_str!("../examples/handler.s")).unwrap();
        let mut machine = load(16 << 20, &handler, &elf, &[], &[], true).unwrap();
        let mut input = SerialInput::default();
        let mut terminal = Terminal::default();
        machine.run(20_000);
        assert_eq!(machine.cpu.state.run, RunState::Waiting);
        input.send(terminal.feed(&machine.bus.take_output()), &mut machine.bus);
        assert_eq!(input.pending.len(), 14);

        machine.run(20_000);
        assert_eq!(machine.cpu.state.run, RunState::Waiting);
        input.pump(&mut machine.bus);
        machine.run(20_000);
        assert_eq!(machine.cpu.state.run, RunState::Halted);
        assert_eq!(machine.bus.take_output(), message.repeat(9));
    }

    #[test]
    fn serial_input_keeps_large_responses_and_later_keys_in_order() {
        let mut board = Board::new(16 << 20, &[]).unwrap();
        let mut input = SerialInput::default();
        let mut terminal = Terminal::default();
        let columns = (1..=132).map(|column| column.to_string()).collect::<Vec<_>>().join("/");
        let command = format!("\x1b[132$|\x1bP2$t{columns}\x1b\\\x1b[2$w");
        let reply = terminal.feed(command.as_bytes());
        assert_eq!(reply, format!("\x1bP2$u{columns}\x1b\\").into_bytes());
        assert!(reply.len() > 256);

        input.send(reply.iter().copied(), &mut board);
        input.send(b"K".iter().copied(), &mut board);
        for expected in reply.into_iter().chain(b"K".iter().copied()) {
            assert_eq!(board.read(UART, Width::Word, Mode::Kernel).unwrap(), u32::from(expected));
            input.pump(&mut board);
        }
        assert!(input.pending.is_empty());
        assert_eq!(board.read(UART + 8, Width::Word, Mode::Kernel).unwrap(), 2);

        input.send(std::iter::repeat_n(b'R', INPUT_BACKLOG + 257), &mut board);
        assert_eq!(input.pending.len(), INPUT_BACKLOG);
        assert_eq!(board.read(UART + 8, Width::Word, Mode::Kernel).unwrap(), 7);
    }
}
