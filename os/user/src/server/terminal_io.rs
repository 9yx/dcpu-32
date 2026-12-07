//! Terminal requests keep their input queued until a read can complete.
use super::{read_reply, BlockDevice, Server, SIGTTIN};
use crate::{
    descriptors::{OpenFile, OpenFiles},
    filesystem::{FileSystem, Node, RemoteHandle},
    protocol::{Message, INLINE, READ, READ_BUFFER, READ_PIPE, READ_VECTOR},
    terminal::{ReadTimer, Terminal},
    termios::{Termios, ICANON, TOSTOP},
    EAGAIN, EINVAL, EIO,
};
use dcpu32_os_abi::{signal::RESTART_DEFERRED, IO_BUFFER_MAX};

#[derive(Clone, Copy)]
enum Delivery {
    Inline,
    Buffer,
    Vector,
}

#[derive(Clone, Copy)]
pub(super) enum OutputWait {
    Write(TerminalWrite),
    Drain(TerminalDrain),
}

#[derive(Clone, Copy)]
pub(super) struct TerminalWrite {
    pub(super) file: OpenFile,
    pub(super) count: usize,
}

#[derive(Clone, Copy)]
pub(super) struct TerminalAttrs {
    pub(super) attrs: Termios,
    pub(super) flush: bool,
}

impl TerminalAttrs {
    pub(super) fn apply(
        self, terminal: &mut Terminal, get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Result<(), u32> {
        if self.flush {
            discard_terminal_input(terminal, get)?;
        }
        terminal.set_attrs(self.attrs);
        Ok(())
    }
}

pub(super) fn discard_terminal_input(
    terminal: &mut Terminal, mut get: impl FnMut() -> Result<Option<u8>, u32>,
) -> Result<(), u32> {
    while get()?.is_some() {}
    terminal.flush_input();
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum TerminalDrain {
    Console(Option<TerminalAttrs>),
    Pty { index: usize, change: Option<(u32, Termios)> },
}

impl TerminalDrain {
    pub(super) fn complete_pty<D: BlockDevice>(
        fs: &mut FileSystem<'_, D>, node: Node, change: Option<(u32, Termios)>,
    ) -> Result<(), u32> {
        match change {
            Some(change) => fs.pty_attrs(node, Some(change)).map(|_| ()),
            None => fs.pty_control(node, crate::pty::PtyControl::Drain).map(|_| ()),
        }
    }

    pub(super) fn release(self, files: &mut OpenFiles) {
        if let Self::Pty { index, .. } = self {
            files.release_io(OpenFile::Filesystem(index));
        }
    }
}

pub(super) fn check_pty_change(
    control: fn(u32, Message) -> Result<Message, u32>, caller: u32, node: Node, deferred: bool,
) -> Result<(), u32> {
    use dcpu32_os_abi::terminal::{ACCESS, CHANGE};
    if let Some(slave) = node.pty_slave() {
        control(caller, [ACCESS, slave.number(), CHANGE, u32::from(deferred)])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        archive::NoDisk,
        protocol::{
            GETPID, TCDRAIN, TCFLUSH, TCGETATTR, TCGETATTR_BUFFER, TCSETATTR,
            TCSETATTR_BUFFER, TCSETATTR_TIMED, TERMIOS_ECHOCTL,
        },
        termios::{
            Termios, ECHOCTL, ECHONL, IEXTEN, IGNCR, IXOFF, OCRNL, OPOST, READ_CONTROLS_PRESENT, TCIFLUSH, TCIOFLUSH,
            TCOFLUSH, VLNEXT, VMIN, VQUIT, VTIME, VWERASE,
        },
        EBADF,
    };
    use core::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn terminal_output_state_distinguishes_devices_and_follows_alias_writes() {
        extern crate std;
        use core::cell::RefCell;
        use crate::{
            ninep::{ArchiveMount, PtyExport, Session, StandardDevices, TerminalConnection},
            protocol::{DUP2, OPEN_BEGIN, OPEN_CHUNK, PTY_CONTROL, PTY_GRANT, PTY_UNLOCK, TERMINAL_OUTPUT_STATE, WRITE},
            O_NOCTTY, O_RDWR,
        };

        std::thread_local! {
            static NAMESPACE: RefCell<Session<StandardDevices>> = RefCell::new(Session::new(
                StandardDevices::with_entropy(|bytes| { bytes.fill(0x5a); Ok(()) })
                    .with_ptys(std::boxed::Box::leak(std::boxed::Box::new(PtyExport::new()))),
                512,
            ));
        }
        fn exchange(frame: &mut [u8], len: usize) -> Result<usize, u32> {
            let mut output = [0; 512];
            let len = NAMESPACE.with_borrow_mut(|peer| peer.handle(&frame[..len], &mut output).unwrap());
            frame[..len].copy_from_slice(&output[..len]);
            Ok(len)
        }
        let mut frame = [0; 512];
        let mut terminal = TerminalConnection::new();
        let mut mount = ArchiveMount::devices(&mut frame, exchange).with_terminal(&mut terminal);
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut [])
            .with_terminal_session(|_| Ok(1))
            .with_terminal_control(|_, _| Ok([0; 4]));
        server.mount_devices(&mut mount).unwrap();
        let mut call = |request| server.dispatch(1, request, |_| {}, |_| Ok(None));
        fn open(call: &mut impl FnMut(Message) -> Message, path: &[u8]) -> u32 {
            assert_eq!(call([OPEN_BEGIN | (path.len() as u32) << 16, O_RDWR | O_NOCTTY, 0, 0]), [0; 4]);
            let mut reply = [0; 4];
            for (index, chunk) in path.chunks(8).enumerate() {
                let mut bytes = [0; 8];
                bytes[..chunk.len()].copy_from_slice(chunk);
                reply = call([OPEN_CHUNK | (chunk.len() as u32) << 16, (index * 8) as u32,
                    u32::from_le_bytes(bytes[..4].try_into().unwrap()), u32::from_le_bytes(bytes[4..].try_into().unwrap())]);
                assert_eq!(reply[0], 0);
            }
            reply[1]
        }
        let first = open(&mut call, b"/dev/ptmx");
        let second = open(&mut call, b"/dev/ptmx");
        for master in [first, second] {
            assert_eq!(call([PTY_CONTROL, master, PTY_GRANT, 0]), [0; 4]);
            assert_eq!(call([PTY_CONTROL, master, PTY_UNLOCK, 0]), [0; 4]);
        }
        let first = open(&mut call, b"/dev/pts/1");
        let second = open(&mut call, b"/dev/pts/2");
        let one = call([TERMINAL_OUTPUT_STATE, first, 0, 0]);
        let two = call([TERMINAL_OUTPUT_STATE, second, 0, 0]);
        assert_eq!((one[0], one[3], two[0], two[3]), (0, 0, 0, 0));
        assert_ne!(&one[1..3], &two[1..3]);
        assert_eq!(call([DUP2, first, 20, 0]), [0, 20, 0, 0]);
        assert_eq!(call([WRITE | 1 << 16, 20, u32::from(b'x'), 0]), [0, 1, 0, 0]);
        assert_eq!(call([TERMINAL_OUTPUT_STATE, first, 0, 0]), [0, one[1], one[2], 1]);
        assert_eq!(call([TERMINAL_OUTPUT_STATE, second, 0, 0]), two);
    }

    #[test]
    fn a_window_resize_reports_only_changes_and_rolls_back_notification_errors() {
        use crate::{protocol::{TCGETWINSIZE, TCSETWINSIZE}, termios::WinSize};
        use dcpu32_os_abi::signal::SIGWINCH;

        static NOTIFICATIONS: AtomicU64 = AtomicU64::new(0);
        let mut server = Server::new().with_terminal_signal(|signal| {
            assert_eq!(signal, SIGWINCH);
            NOTIFICATIONS.fetch_add(1, Ordering::Relaxed) == 0
        });
        let initial = WinSize::INITIAL.encode();
        let requested = WinSize { ws_row: 38, ws_col: 132 }.encode();
        assert_eq!(server.dispatch(1, [TCSETWINSIZE, 1, initial, 0], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(NOTIFICATIONS.load(Ordering::Relaxed), 0);
        assert_eq!(server.dispatch(1, [TCSETWINSIZE, 1, requested, 0], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(server.dispatch(1, [TCSETWINSIZE, 1, requested, 0], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(NOTIFICATIONS.load(Ordering::Relaxed), 1);
        assert_eq!(server.dispatch(1, [TCSETWINSIZE, 1, initial, 0], |_| {}, |_| panic!()), [EIO, 0, 0, 0]);
        assert_eq!(server.dispatch(1, [TCGETWINSIZE, 0, 0, 0], |_| {}, |_| panic!()), [0, requested, 0, 0]);
    }

    #[test]
    fn deferred_console_read_leaves_the_line_available_when_cancelled() {
        static SELECTED: AtomicU64 = AtomicU64::new(0);
        static RELEASED: AtomicU64 = AtomicU64::new(0);
        let mut server = Server::new()
            .with_deferred_cpu_client(|pid| {
                if pid == 0 {
                    RELEASED.fetch_add(1, Ordering::Relaxed);
                } else {
                    SELECTED.store(u64::from(pid), Ordering::Relaxed);
                }
                true
            })
            .with_buffer_copy(|caller, bytes| {
                assert_eq!(SELECTED.load(Ordering::Relaxed), u64::from(caller));
                assert_eq!(bytes, b"x\n");
                if caller == 1 { Err(EAGAIN) } else { Ok(()) }
            });
        let read = [READ_BUFFER, 0, 0, 2];
        assert_eq!(server.request(1, read, |_| {}, |_| Ok(None)), None);
        assert_eq!(server.request(3, read, |_| {}, |_| Ok(None)), None);
        assert_eq!(server.next_terminal_reply(|_| {}, || Ok(None)), None);
        assert_eq!(SELECTED.load(Ordering::Relaxed), 0);
        let mut input = [b'x', b'\n'].into_iter();
        assert_eq!(server.next_terminal_reply(|_| {}, || Ok(input.next())), Some((3, [0, READ_PIPE | 2, 0, 0])));
        assert_eq!(RELEASED.load(Ordering::Relaxed), 1);
        assert!(server.cancel_io(1));
        assert!(!server.waits_for_terminal());
    }

    #[test]
    fn legacy_attributes_leave_read_controls_and_pending_timeouts_intact() {
        let mut server = Server::new().with_poll_clock(|| Ok(17));
        let mut attrs = Termios::INITIAL;
        attrs.c_lflag = 0;
        let (flags, chars) = attrs.encode();
        let controls = u32::from(u16::from_le_bytes([0, 1]));
        assert_eq!(server.dispatch(1, [TCSETATTR_TIMED, controls << 16, flags, chars], |_| {}, |_| Ok(None)), [0; 4]);
        assert_eq!(server.dispatch(1, [TCSETATTR, 0, flags, chars], |_| {}, |_| Ok(None)), [0; 4]);
        assert_eq!(server.dispatch(1, [TCGETATTR, 0, 0, 0], |_| {}, |_| Ok(None)),
            [0, flags, chars, READ_CONTROLS_PRESENT | controls]);
        assert_eq!(server.request(1, [READ | 1 << 16, 0, 0, 0], |_| {}, |_| Ok(None)), None);
        assert_eq!(server.io_deadline(), Some(100_017));
        assert_eq!(server.dispatch(3, [GETPID, 0, 0, 0], |_| {}, |_| Ok(None)), [0, 3, 0, 0]);
        assert!(server.cancel_io(1));
        assert_eq!(server.io_deadline(), None);
    }

    #[test]
    fn buffered_attributes_preserve_new_modes_across_legacy_requests() {
        const LEN: u32 = Termios::WIRE_LEN as u32;
        const LEGACY: u32 = Termios::LEGACY_WIRE_LEN as u32;
        let mut server = Server::new()
            .with_input_copy(|_, dst| {
                let mut attrs = Termios {
                    c_iflag: IGNCR | (1 << 31),
                    c_oflag: OPOST | OCRNL,
                    c_cflag: 1,
                    ..Termios::INITIAL
                }.with_read_controls(0x0201);
                if dst.len() == Termios::WIRE_LEN {
                    attrs.c_lflag |= ECHONL;
                    attrs.c_cc[VQUIT] = b'!';
                }
                dst.copy_from_slice(&attrs.to_wire()[..dst.len()]);
                Ok(())
            })
            .with_buffer_copy(|_, data| {
                let mut attrs = Termios { c_iflag: IGNCR, c_oflag: OPOST | OCRNL, c_cflag: 0, ..Termios::INITIAL }
                    .with_read_controls(0x0201);
                if data.len() == Termios::WIRE_LEN {
                    attrs.c_lflag |= ECHONL;
                    attrs.c_cc[VQUIT] = b'!';
                } else {
                    attrs.c_lflag &= !(IEXTEN | ECHOCTL);
                }
                assert_eq!(data, &attrs.to_wire()[..data.len()]);
                Ok(())
            });
        assert_eq!(
            server.dispatch(1, [TCSETATTR_BUFFER, 0, 0, LEGACY - 1], |_| {}, |_| panic!()),
            [EINVAL, 0, 0, 0],
        );
        assert_eq!(server.terminal.attrs, Termios::INITIAL);
        assert_eq!(
            server.dispatch(1, [TCSETATTR_BUFFER | TERMIOS_ECHOCTL, 0, 0, LEN], |_| {}, |_| panic!()),
            [0; 4],
        );
        assert_eq!(
            server.dispatch(1, [TCSETATTR_BUFFER, 0, 0, LEGACY], |_| {}, |_| panic!()),
            [0; 4],
        );
        assert_eq!(
            server.dispatch(1, [TCGETATTR_BUFFER, 0, 0, LEGACY], |_| {}, |_| panic!()),
            [0, LEGACY, 0, 0],
        );
        let legacy = Termios { c_iflag: 0, ..Termios::INITIAL };
        let (flags, chars) = legacy.encode();
        assert_eq!(
            server.dispatch(1, [TCSETATTR, 0, flags, chars], |_| {}, |_| panic!()),
            [0; 4],
        );
        assert_eq!(
            server.dispatch(1, [TCGETATTR_BUFFER | TERMIOS_ECHOCTL, 0, 0, LEN], |_| {}, |_| panic!()),
            [0, LEN, 0, 0],
        );
    }

    #[test]
    fn flow_wire_clients_can_change_flow_without_overwriting_word_erase() {
        const FLOW_LEN: u32 = Termios::FLOW_WIRE_LEN as u32;
        let mut server = Server::new()
            .with_input_copy(|_, dst| {
                let mut requested = Termios::INITIAL;
                requested.c_iflag |= IXOFF;
                requested.c_lflag &= !IEXTEN;
                dst.copy_from_slice(&requested.to_wire()[..dst.len()]);
                Ok(())
            })
            .with_buffer_copy(|_, data| {
                assert_eq!(data.len(), 27);
                let flags = u32::from_le_bytes(data[12..16].try_into().unwrap());
                assert_eq!(flags, Termios::INITIAL.c_lflag & !(IEXTEN | ECHOCTL));
                assert_eq!(u32::from_le_bytes(data[..4].try_into().unwrap()), Termios::INITIAL.c_iflag | IXOFF);
                Ok(())
            });
        server.terminal.attrs.c_cc[VWERASE] = b'#';
        assert_eq!(server.dispatch(1, [TCSETATTR_BUFFER, 0, 0, FLOW_LEN], |_| {}, |_| panic!()), [0; 4]);
        assert_ne!(server.terminal.attrs.c_lflag & IEXTEN, 0);
        assert_eq!(server.terminal.attrs.c_cc[VWERASE], b'#');
        assert_eq!(server.terminal.attrs.c_iflag, Termios::INITIAL.c_iflag | IXOFF);
        assert_eq!(server.dispatch(1, [TCGETATTR_BUFFER, 0, 0, FLOW_LEN], |_| {}, |_| panic!()), [0, FLOW_LEN, 0, 0]);
    }

    #[test]
    fn word_erase_wire_clients_preserve_literal_next() {
        let previous_len = Termios::WERASE_WIRE_LEN as u32;
        let mut server = Server::new()
            .with_input_copy(|_, dst| {
                let mut requested = Termios::INITIAL;
                requested.c_lflag &= !IEXTEN;
                requested.c_cc[VWERASE] = b'w';
                dst.copy_from_slice(&requested.to_wire()[..dst.len()]);
                Ok(())
            })
            .with_buffer_copy(|_, data| {
                assert_eq!(data.len(), 28);
                assert_eq!(data[27], b'w');
                Ok(())
            });
        server.terminal.attrs.c_cc[VLNEXT] = b'v';
        assert_eq!(server.dispatch(1, [TCSETATTR_BUFFER, 0, 0, previous_len], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(server.terminal.attrs.c_lflag & IEXTEN, 0);
        assert_eq!(server.terminal.attrs.c_cc[VWERASE], b'w');
        assert_eq!(server.terminal.attrs.c_cc[VLNEXT], b'v');
        assert_eq!(server.dispatch(1, [TCGETATTR_BUFFER, 0, 0, previous_len], |_| {}, |_| panic!()), [0, previous_len, 0, 0]);
    }

    #[test]
    fn same_length_legacy_attributes_preserve_echoctl() {
        const LEN: u32 = Termios::WIRE_LEN as u32;
        let mut server = Server::new()
            .with_input_copy(|_, dst| {
                let mut requested = Termios::INITIAL;
                requested.c_lflag &= !ECHOCTL;
                dst.copy_from_slice(&requested.to_wire());
                Ok(())
            })
            .with_buffer_copy(|_, data| {
                let local = u32::from_le_bytes(data[12..16].try_into().unwrap());
                assert_eq!(local, Termios::INITIAL.c_lflag & !ECHOCTL);
                Ok(())
            });
        assert_eq!(server.dispatch(1, [TCGETATTR_BUFFER, 0, 0, LEN], |_| {}, |_| panic!()), [0, LEN, 0, 0]);
        assert_eq!(server.dispatch(1, [TCSETATTR_BUFFER, 0, 0, LEN], |_| {}, |_| panic!()), [0; 4]);
        assert_ne!(server.terminal.attrs.c_lflag & ECHOCTL, 0);
        assert_eq!(server.dispatch(1, [TCSETATTR_BUFFER | TERMIOS_ECHOCTL, 0, 0, LEN - 1], |_| {}, |_| panic!()),
            [EINVAL, 0, 0, 0]);
        assert_eq!(server.dispatch(1, [TCSETATTR_BUFFER | TERMIOS_ECHOCTL, 0, 0, LEN], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(server.terminal.attrs.c_lflag & ECHOCTL, 0);
    }

    #[test]
    fn stopped_attribute_change_keeps_the_buffer_grant_for_restart() {
        let mut server = Server::new()
            .with_terminal_access(|_, _| Err(RESTART_DEFERRED), |bits| (bits, 0))
            .with_input_copy(|_, _| panic!("cannot consume a grant before retry"));
        let request = [
            TCSETATTR_BUFFER | crate::termios::TCSAFLUSH << 16,
            0,
            0,
            Termios::WIRE_LEN as u32,
        ];
        assert_eq!(
            server.dispatch(1, request, |_| panic!(), |_| panic!()),
            [RESTART_DEFERRED, 0, 0, 0],
        );
        assert_eq!(server.terminal.attrs, Termios::INITIAL);
    }

    #[test]
    fn uart_errors_are_latched_until_a_successful_acknowledgement() {
        use crate::protocol::TERMINAL_QUEUE_STATUS;

        let mut server = Server::new();
        server.record_uart_errors(crate::termios::UART_OVERRUN);
        server.record_uart_errors(crate::termios::UART_FRAMING_ERROR);
        let mut status = |fd, acknowledge| server.dispatch(
            1, [TERMINAL_QUEUE_STATUS, fd, acknowledge, 0], |_| panic!(), |_| Ok(None),
        );
        assert_eq!(status(100, 1)[0], crate::EBADF);
        assert_eq!(status(0, 0), [0, 0, 0, 12]);
        assert_eq!(status(0, 0), [0, 0, 0, 12]);
        assert_eq!(status(0, 1), [0, 0, 0, 12]);
        assert_eq!(status(0, 1), [0; 4]);
    }

    #[test]
    fn uart_parity_is_checked_when_the_error_arrives() {
        use crate::termios::{INPCK, UART_PARITY_ERROR};

        let mut server = Server::new();
        server.record_uart_errors(UART_PARITY_ERROR);
        assert!(!server.terminal.queue_status(false).parity_error);
        server.terminal.attrs.c_iflag |= INPCK;
        server.record_uart_errors(UART_PARITY_ERROR);
        server.terminal.attrs.c_iflag &= !INPCK;
        assert!(server.terminal.queue_status(true).parity_error);
        assert!(!server.terminal.queue_status(false).parity_error);
    }

    #[test]
    fn break_control_requires_terminal_write_access_and_job_control() {
        use crate::protocol::TERMINAL_SET_BREAK;

        let mut server = Server::new();
        server.terminal_output_line = |line, asserted| {
            assert_eq!(line, crate::termios::TerminalOutputLine::Break);
            assert!(asserted);
            Ok(())
        };
        let mut set = |fd, asserted| server.dispatch(
            1, [TERMINAL_SET_BREAK, fd, asserted, 0], |_| panic!(), |_| Ok(None),
        )[0];
        assert_eq!(set(0, 0), crate::EBADF);
        assert_eq!(set(1, 1), 0);
        server.terminal_access = |_, signal| {
            assert_eq!(signal, dcpu32_os_abi::signal::SIGTTOU);
            Err(crate::EIO)
        };
        assert_eq!(server.dispatch(
            1, [TERMINAL_SET_BREAK, 1, 0, 0], |_| panic!(), |_| Ok(None),
        )[0], crate::EIO);
    }

    #[test]
    fn priority_byte_reaches_stopped_terminal_without_translation_or_resume() {
        use crate::protocol::{TCFLOW, TERMINAL_PRIORITY_BYTE};
        let mut server = Server::new();
        assert_eq!(server.dispatch(1, [TCFLOW, 1, crate::termios::TCOOFF, 0], |_| panic!(), |_| Ok(None)), [0; 4]);
        let mut output = None;
        assert_eq!(server.dispatch(1, [TERMINAL_PRIORITY_BYTE, 1, 10, 0], |b| assert!(output.replace(b).is_none()), |_| Ok(None)), [0; 4]);
        assert_eq!(output, Some(10));
        assert!(server.terminal.output_stopped());
        assert_eq!(server.dispatch(1, [TERMINAL_PRIORITY_BYTE, 0, 0, 0], |_| panic!(), |_| Ok(None))[0], crate::EBADF);
    }

    fn allow_deferred_console_change(_: u32, request: Message) -> Result<Message, u32> {
        use dcpu32_os_abi::terminal::{ACCESS, CHANGE, CONSOLE};
        assert_eq!(request, [ACCESS, CONSOLE, CHANGE, 1]);
        Ok([0; 4])
    }

    #[test]
    fn console_attributes_are_copied_at_submission_and_applied_after_drain() {
        use crate::protocol::TCFLOW;
        use crate::termios::{TCOFLUSH, TCOOFF, TCOON, TCSADRAIN};

        static COPIES: AtomicU64 = AtomicU64::new(0);
        let mut server = Server::new().with_terminal_control(allow_deferred_console_change).with_input_copy(|caller, dst| {
            assert_eq!(caller, 1);
            COPIES.fetch_add(1, Ordering::Relaxed);
            let mut attrs = Termios::INITIAL;
            attrs.c_lflag = 0;
            dst.copy_from_slice(&attrs.to_wire());
            Ok(())
        });
        let unopened = |_| panic!("output must remain stopped");
        assert_eq!(server.dispatch(1, [TCFLOW, 1, TCOOFF, 0], unopened, |_| Ok(None)), [0; 4]);
        let mut input = b"a\n".iter().copied();
        assert_eq!(
            server.dispatch(1, [READ | 2 << 16, 0, 0, 0], unopened, |_| Ok(input.next())),
            read_reply(2, *b"a\n\0\0\0\0\0\0"),
        );
        let change = [TCSETATTR_BUFFER | TCSADRAIN << 16, 0, 0, Termios::WIRE_LEN as u32];
        assert_eq!(server.request(1, change, unopened, |_| Ok(None)), None);
        assert!(server.has_interruptible_wait(1));
        assert_eq!(COPIES.load(Ordering::Relaxed), 1);
        assert_eq!(server.terminal.attrs.c_lflag, Termios::INITIAL.c_lflag);
        assert_eq!(server.next_terminal_output_reply(unopened, || panic!()), None);
        assert!(server.cancel_io(1));
        assert!(server.transfers.iter().all(|transfer| transfer.terminal_drain.is_none()));
        assert_eq!(server.request(1, change, unopened, |_| Ok(None)), None);
        assert_eq!(server.dispatch(3, [TCFLUSH, 1, TCOFLUSH, 0], unopened, |_| Ok(None)), [0; 4]);
        assert_eq!(server.next_terminal_output_reply(unopened, || panic!()), Some((1, [0; 4])));
        assert_eq!(server.terminal.attrs.c_lflag, Termios::INITIAL.c_lflag & ECHOCTL);
        assert_eq!(COPIES.load(Ordering::Relaxed), 2);
        assert_eq!(server.dispatch(3, [TCFLOW, 1, TCOON, 0], unopened, |_| Ok(None)), [0; 4]);
        assert_eq!(server.next_terminal_output_reply(unopened, || panic!()), None);
    }

    #[test]
    fn sibling_drains_cancel_and_resume_by_endpoint() {
        use crate::protocol::TCFLOW;
        use crate::termios::{TCOOFF, TCOON};

        let mut server = Server::new().with_terminal_control(allow_deferred_console_change);
        let stopped = |_| panic!("output must remain stopped");
        assert_eq!(server.dispatch(1, [TCFLOW, 1, TCOOFF, 0], stopped, |_| Ok(None)), [0; 4]);
        let mut input = b"a\n".iter().copied();
        server.dispatch(1, [READ | 2 << 16, 0, 0, 0], stopped, |_| Ok(input.next()));

        for caller in [3, 4] {
            assert_eq!(server.request_for_process(caller, 1, [TCDRAIN, 1, 0, 0], stopped, |_| Ok(None)), None);
            assert!(server.has_interruptible_wait(caller));
        }
        assert!(server.cancel_io(3));
        assert!(!server.has_interruptible_wait(3));
        assert!(server.has_interruptible_wait(4));
        assert_eq!(server.next_terminal_output_reply(stopped, || panic!()), None);

        let mut saw_echo = false;
        let mut put = |byte| saw_echo |= byte == b'a';
        assert_eq!(server.dispatch(1, [TCFLOW, 1, TCOON, 0], &mut put, |_| Ok(None)), [0; 4]);
        assert_eq!(server.next_terminal_output_reply(put, || panic!()), Some((4, [0; 4])));
        assert_eq!(server.next_terminal_output_reply(|_| panic!("echo delivered twice"), || panic!()), None);
        assert!(saw_echo);
    }

    #[test]
    fn failed_bulk_copy_leaves_raw_bytes_for_the_next_read() {
        const EFAULT: u32 = 14;
        let mut scratch = [0; 32];
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_buffer_copy(|_, _| Err(EFAULT));
        server.terminal.attrs.c_lflag = 0;
        let mut input = b"ab".iter().copied();
        assert_eq!(
            server.dispatch(1, [READ_BUFFER, 0, 0, 16], |_| {}, |_| Ok(input.next())),
            [EFAULT, 0, 0, 0]
        );
        assert_eq!(
            server.dispatch(1, [READ | 2 << 16, 0, 0, 0], |_| {}, |_| Ok(None)),
            read_reply(2, *b"ab\0\0\0\0\0\0")
        );
    }

    #[test]
    fn deferred_canonical_copy_failure_preserves_the_line_and_its_delimiter() {
        extern crate std;
        use core::cell::RefCell;
        use crate::{
            ninep::{ArchiveMount, Session, StandardDevices, TerminalConnection},
            protocol::{OPEN_BEGIN, OPEN_CHUNK, WRITE_FILE_BUFFER}, O_RDONLY,
        };

        std::thread_local! {
            static NAMESPACE: RefCell<Session<StandardDevices>> =
                const { RefCell::new(Session::new(StandardDevices::EMPTY, 512)) };
        }
        fn exchange(frame: &mut [u8], len: usize) -> Result<usize, u32> {
            let mut output = [0; 512];
            let len = NAMESPACE.with_borrow_mut(|peer| peer.handle(&frame[..len], &mut output).unwrap());
            frame[..len].copy_from_slice(&output[..len]);
            Ok(len)
        }

        const EFAULT: u32 = 14;
        const OUTPUT: &[u8] = b"buffered console output";
        let mut frame = [0; 512];
        let mut scratch = [0; 32];
        let mut terminal = TerminalConnection::new();
        let mut mount = ArchiveMount::devices(&mut frame, exchange).with_terminal(&mut terminal);
        let mut server = Server::with_process_ops(
            NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch,
        )
            .with_terminal_session(|_| Ok(1))
            .with_input_copy(|_, buffer| {
                buffer.copy_from_slice(OUTPUT);
                Ok(())
            })
            .with_buffer_copy(|_, bytes| {
                assert_eq!(bytes, b"hello terminal\n");
                Err(EFAULT)
            });
        server.mount_devices(&mut mount).unwrap();
        assert_eq!(server.dispatch(1, [OPEN_BEGIN | 8 << 16, O_RDONLY, 0, 0], |_| {}, |_| Ok(None)), [0; 4]);
        let path = [u32::from_le_bytes(*b"/dev"), u32::from_le_bytes(*b"/tty")];
        let [0, tty, 0, 0] = server.dispatch(1, [OPEN_CHUNK | 8 << 16, 0, path[0], path[1]], |_| {}, |_| Ok(None)) else {
            panic!("unable to open /dev/tty")
        };
        let mut input = b"hello ".iter().copied();
        assert_eq!(
            server.request(1, [READ_BUFFER, tty, 0, 30], |_| {}, |_| Ok(input.next())),
            None,
        );
        let mut input = b"terminal\nnext\n".iter().copied();
        assert_eq!(
            server.next_terminal_reply(|_| {}, || Ok(input.next())),
            Some((1, [EFAULT, 0, 0, 0])),
        );
        server = server.with_buffer_copy(|_, bytes| {
            assert_eq!(bytes, b"hello terminal\n");
            Ok(())
        });
        assert_eq!(
            server.dispatch(1, [READ_VECTOR, tty, 0, 30], |_| {}, |_| Ok(input.next())),
            [0, 15, 0, 0],
        );
        assert_eq!(
            server.dispatch(1, [READ | 8 << 16, 0, 0, 0], |_| {}, |_| Ok(input.next())),
            read_reply(5, *b"next\n\0\0\0"),
        );
        let mut output = [0; OUTPUT.len()];
        let mut written = 0;
        let reply = server.dispatch(1, [WRITE_FILE_BUFFER, 2, 0, OUTPUT.len() as u32], |byte| {
            output[written] = byte;
            written += 1;
        }, |_| Ok(None));
        assert_eq!(reply, [0, OUTPUT.len() as u32, 0, 0]);
        assert_eq!(&output, OUTPUT);
    }

    #[test]
    fn queue_status_snapshots_accepted_input_and_deferred_echo_without_consuming_them() {
        use crate::protocol::{TCFLOW, TERMINAL_QUEUE_STATUS};
        use crate::termios::TCOOFF;

        let mut server = Server::new();
        let mut bytes = b"abc".iter().copied();
        server.poll_terminal(|| Ok(bytes.next())).unwrap();
        assert_eq!(server.dispatch(1, [TCFLOW, 1, TCOOFF, 0], |_| {}, |_| panic!()), [0; 4]);
        server.terminal.write(b"xy", &mut |_| panic!());
        for fd in [0, 1] {
            assert_eq!(server.dispatch(1, [TERMINAL_QUEUE_STATUS, fd, 0, 0], |_| {}, |_| panic!()), [0, 3, 2, 1]);
        }
        assert_eq!(server.dispatch(1, [TERMINAL_QUEUE_STATUS, u32::MAX, 0, 0], |_| {}, |_| panic!()), [EBADF, 0, 0, 0]);
    }

    #[test]
    fn input_flush_discards_cooked_and_device_input() {
        let mut server = Server::new();
        let mut line = b"line\nnext".iter().copied();
        assert_eq!(
            server.dispatch(1, [READ | 2 << 16, 0, 0, 0], |_| {}, |_| Ok(line.next())),
            read_reply(2, *b"li\0\0\0\0\0\0"),
        );
        assert_eq!(server.dispatch(1, [TCDRAIN, 0, 0, 0], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(server.dispatch(1, [TCFLUSH, 0, TCOFLUSH, 0], |_| {}, |_| panic!()), [0; 4]);
        assert_eq!(server.dispatch(1, [TCFLUSH, 0, 3, 0], |_| {}, |_| panic!()), [EINVAL, 0, 0, 0]);
        assert_eq!(server.dispatch(1, [TCDRAIN, u32::MAX, 0, 0], |_| {}, |_| panic!()), [EBADF, 0, 0, 0]);
        assert_eq!(server.dispatch(1, [TCFLUSH, 1, TCIFLUSH, 0], |_| {}, |_| Ok(line.next())), [0; 4]);
        assert_eq!(line.next(), None);
        let mut fresh = b"ok\n".iter().copied();
        assert_eq!(
            server.dispatch(1, [READ | 8 << 16, 0, 0, 0], |_| {}, |_| Ok(fresh.next())),
            read_reply(3, *b"ok\n\0\0\0\0\0"),
        );
    }

    #[test]
    fn refill_after_input_flush_restarts_the_interbyte_timer_at_the_same_count() {
        static NOW: AtomicU64 = AtomicU64::new(0);
        let mut server = Server::new().with_poll_clock(|| Ok(NOW.load(Ordering::Relaxed)));
        server.terminal.attrs.c_lflag = 0;
        server.terminal.attrs.c_cc[VMIN] = 3;
        server.terminal.attrs.c_cc[VTIME] = 1;
        let mut input = Some(b'a');
        assert_eq!(server.request(1, [READ | 8 << 16, 0, 0, 0], |_| {}, |_| Ok(input.take())), None);
        assert_eq!(server.io_deadline(), Some(100_000));
        assert_eq!(server.dispatch(3, [TCFLUSH, 0, TCIOFLUSH, 0], |_| {}, |_| Ok(None)), [0; 4]);
        NOW.store(100_000, Ordering::Relaxed);
        let mut input = Some(b'b');
        assert_eq!(server.next_terminal_reply(|_| {}, || Ok(input.take())), None);
        assert_eq!(server.io_deadline(), Some(200_000));
        NOW.store(200_000, Ordering::Relaxed);
        assert_eq!(server.next_terminal_reply(|_| {}, || Ok(None)), Some((1, read_reply(1, *b"b\0\0\0\0\0\0\0"))));
    }
}

#[derive(Clone, Copy)]
pub(super) struct TerminalRead {
    count: usize,
    delivery: Delivery,
    timer: ReadTimer,
    handle: Option<RemoteHandle>,
    held: Option<OpenFile>,
}

impl TerminalRead {
    pub(super) const EMPTY: Self = Self {
        count: 0, delivery: Delivery::Inline, timer: ReadTimer::IDLE, handle: None, held: None,
    };

    fn decode([header, _, _, length]: Message, handle: Option<RemoteHandle>) -> Result<Self, u32> {
        let (count, delivery) = match header & 0xffff {
            READ if (header >> 16) as usize <= INLINE => ((header >> 16) as usize, Delivery::Inline),
            READ_BUFFER if header == READ_BUFFER && length as usize <= IO_BUFFER_MAX => {
                (length as usize, Delivery::Buffer)
            }
            READ_VECTOR if header == READ_VECTOR && length <= i32::MAX as u32 => {
                ((length as usize).min(IO_BUFFER_MAX), Delivery::Vector)
            }
            _ => return Err(EINVAL),
        };
        Ok(Self { count, delivery, timer: ReadTimer::IDLE, handle, held: None })
    }

    pub(super) fn release(&mut self, files: &mut OpenFiles) {
        if let Some(file) = self.held.take() {
            files.release_io(file);
        }
        *self = Self::EMPTY;
    }

    fn grant_reply(self, count: usize) -> Message {
        let flag = if matches!(self.delivery, Delivery::Buffer) { READ_PIPE } else { 0 };
        [0, count as u32 | flag, 0, 0]
    }

    fn deliver<D: BlockDevice>(
        self, fs: &mut FileSystem<'_, D>, ready: &[u8],
        mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
    ) -> Result<(usize, Message), u32> {
        let inline = matches!(self.delivery, Delivery::Inline);
        let mut bytes = [0; INLINE];
        let mut deliver = |input: &[u8]| {
            if inline {
                bytes[..input.len()].copy_from_slice(input);
            } else if !input.is_empty() {
                copy(input)?;
            }
            Ok(())
        };
        let count = if let Some(handle) = self.handle {
            fs.read_terminal(handle, self.count, ready, &mut deliver)?
        } else {
            deliver(ready)?;
            ready.len()
        };
        let reply = if inline { read_reply(count as u32, bytes) } else { self.grant_reply(count) };
        Ok((count, reply))
    }
}

impl<D: BlockDevice> Server<'_, D> {
    pub fn next_terminal_output_reply(
        &mut self, mut put: impl FnMut(u8), get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Option<(u32, Message)> {
        use dcpu32_os_abi::terminal::{ACCESS, CHANGE, CONSOLE, WRITE};
        self.terminal.service_output(&mut put);
        let control = self.terminal_control;
        let access = |caller, kind| control(caller, [ACCESS, CONSOLE, kind, 1]).map(|_| ());
        let mut ready = self.terminal_drainers;
        if !self.terminal.output_stopped() {
            ready |= self.terminal_writers;
        }
        while ready != 0 {
            let slot = ready.trailing_zeros() as usize;
            let bit = 1 << slot;
            ready &= !bit;
            let transfer = &mut self.transfers[slot];
            let caller = transfer.endpoint;
            if let Some(write) = transfer.terminal_write {
                let kind = if self.terminal.attrs.c_lflag & TOSTOP != 0 { CHANGE } else { WRITE };
                let allowed = access(caller, kind);
                if allowed == Err(EAGAIN) || !(self.deferred_cpu_client)(caller) {
                    continue;
                }
                transfer.terminal_write = None;
                self.terminal_writers &= !bit;
                let handle = self.files.terminal_handle(write.file);
                let input = &transfer.pipe.internet_buffer()[..write.count];
                let reply = allowed.and_then(|()| super::Request::<D>::send_terminal(
                    &mut self.fs, &mut self.terminal, handle, input, &mut put,
                )).map_or_else(|errno| [errno, 0, 0, 0], |count| [0, count, 0, 0]);
                transfer.pipe.release_hold(&mut self.files);
                self.finish_file_releases();
                return Some((caller, reply));
            }
            let wait = transfer.terminal_drain.expect("pending terminal drain");
            let result = match wait {
                TerminalDrain::Console(_) if self.terminal.output_pending() => continue,
                TerminalDrain::Console(change) => {
                    let allowed = access(caller, CHANGE);
                    if allowed == Err(EAGAIN) || !(self.deferred_cpu_client)(caller) {
                        continue;
                    }
                    allowed.and_then(|()| match change {
                        Some(change) => change.apply(&mut self.terminal, get),
                        None => Ok(()),
                    })
                }
                TerminalDrain::Pty { index, change } => {
                    let node = self.files.file_ref(index).node;
                    let operation = if change.is_some() {
                        crate::pty::PtyControl::AttributesDrainReady
                    } else {
                        crate::pty::PtyControl::Drain
                    };
                    let ready = check_pty_change(self.terminal_control, caller, node, true)
                        .and_then(|()| self.fs.pty_control(node, operation).map(|_| ()));
                    if ready == Err(EAGAIN) || !(self.deferred_cpu_client)(caller) {
                        continue;
                    }
                    let result = ready.and_then(|()| match change {
                        Some(change) => TerminalDrain::complete_pty(&mut self.fs, node, Some(change)),
                        None => Ok(()),
                    });
                    if result == Err(EAGAIN) {
                        (self.deferred_cpu_client)(0);
                        continue;
                    }
                    result
                }
            };
            self.terminal_drainers &= !bit;
            transfer.terminal_drain = None;
            wait.release(&mut self.files);
            self.finish_file_releases();
            return Some((caller, result.map_or_else(|errno| [errno, 0, 0, 0], |()| [0; 4])));
        }
        None
    }

    pub(super) fn begin_terminal_read(
        &mut self, slot: usize, request: Message, file: OpenFile, nonblocking: bool,
        put: impl FnMut(u8), get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        let mut read = match TerminalRead::decode(request, self.files.terminal_handle(file)) {
            Ok(read) => read,
            Err(errno) => return Some([errno, 0, 0, 0]),
        };
        if read.count == 0 {
            return Some([0; 4]);
        }
        let caller = self.transfers[slot].endpoint;
        match (self.terminal_access)(caller, SIGTTIN) {
            Ok(()) => {
                if let Some(reply) = self.try_terminal_read(caller, &mut read, nonblocking, false, put, get) {
                    return Some(reply);
                }
                if nonblocking {
                    return Some([EAGAIN, 0, 0, 0]);
                }
            }
            // Stopped readers keep their grant until the terminal allows them to resume.
            Err(RESTART_DEFERRED) => (),
            Err(errno) => return Some([errno, 0, 0, 0]),
        }
        self.files.retain(file);
        read.held = Some(file);
        self.terminal_reads[slot] = read;
        self.terminal_waiters |= 1 << slot;
        None
    }

    pub fn next_terminal_reply(
        &mut self, mut put: impl FnMut(u8), mut get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Option<(u32, Message)> {
        if !self.waits_for_terminal() {
            return None;
        }
        let (allowed, denied) = (self.terminal_readers)(self.terminal_waiters);
        let mut waiters = self.terminal_waiters;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            let bit = 1 << slot;
            waiters &= !bit;
            let caller = self.transfers[slot].endpoint;
            if denied & bit != 0 {
                if !(self.deferred_cpu_client)(caller) {
                    continue;
                }
                self.terminal_waiters &= !bit;
                self.terminal_reads[slot].release(&mut self.files);
                self.finish_file_releases();
                return Some((caller, [EIO, 0, 0, 0]));
            }
            if allowed & bit == 0 {
                self.terminal_reads[slot].timer = ReadTimer::IDLE;
                continue;
            }
            let mut read = self.terminal_reads[slot];
            let reply = self.try_terminal_read(caller, &mut read, false, true, &mut put, &mut get);
            self.terminal_reads[slot] = read;
            if let Some(reply) = reply {
                self.terminal_waiters &= !bit;
                self.terminal_reads[slot].release(&mut self.files);
                self.finish_file_releases();
                return Some((caller, reply));
            }
        }
        None
    }

    pub(super) fn terminal_deadline(&self) -> Option<u64> {
        let mut waiters = self.terminal_waiters;
        let mut earliest = None;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            if let Some(deadline) = self.terminal_reads[slot].timer.deadline {
                earliest = Some(earliest.map_or(deadline, |previous: u64| previous.min(deadline)));
            }
        }
        earliest
    }

    fn try_terminal_read(
        &mut self, caller: u32, read: &mut TerminalRead, nonblocking: bool, deferred: bool,
        put: impl FnMut(u8), get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        let cpu_client = self.deferred_cpu_client;
        let admit = || !deferred || cpu_client(caller);
        let copy = |input: &[u8]| (self.copy_caller)(caller, input);
        let delivery_error = |errno| {
            if deferred && errno == EAGAIN {
                // Keep the input and request for the cancellation event.
                cpu_client(0);
                None
            } else {
                Some([errno, 0, 0, 0])
            }
        };
        if self.terminal.attrs.c_lflag & ICANON != 0 {
            read.timer = ReadTimer::IDLE;
            let input = match self.terminal.canonical_line(read.count, put, get) {
                Ok(input) => input?,
                Err(errno) => return admit().then_some([errno, 0, 0, 0]),
            };
            if !admit() {
                return None;
            }
            let (count, reply) = match read.deliver(&mut self.fs, input, copy) {
                Ok(result) => result,
                Err(errno) => return delivery_error(errno),
            };
            self.terminal.consume_line(count);
            return Some(reply);
        }

        if let Err(errno) = self.terminal.poll_input(get) {
            return admit().then_some([errno, 0, 0, 0]);
        }
        let available = self.terminal.raw_available();
        let ready = if nonblocking {
            Ok(available != 0)
        } else {
            read.timer.ready(
                self.terminal.attrs.read_controls(),
                read.count,
                available,
                self.terminal.received(),
                self.poll_clock,
            )
        };
        match ready {
            Ok(false) => return None,
            Err(errno) => return admit().then_some([errno, 0, 0, 0]),
            Ok(true) if !admit() => return None,
            Ok(true) => (),
        }
        let count = available.min(read.count);
        let mut inline = [0; INLINE];
        let output = if matches!(read.delivery, Delivery::Inline) {
            &mut inline[..count]
        } else if let Some(output) = self.scratch.get_mut(..count) {
            output
        } else {
            return Some([EIO, 0, 0, 0]);
        };
        self.terminal.raw_prefix(output);
        let (count, reply) = match read.deliver(&mut self.fs, output, copy) {
            Ok(result) => result,
            Err(errno) => return delivery_error(errno),
        };
        if count != 0 || matches!(read.delivery, Delivery::Inline) {
            self.terminal.consume_raw(count, put);
        }
        Some(reply)
    }
}
