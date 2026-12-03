use dcpu32::assembler::assemble;
use dcpu32::board::{Board, ETHERNET, ETHERNET_FRAME_MAX, ETHERNET_IRQ};
use dcpu32::ports::{Bus, Mode, Width};
use std::net::UdpSocket;
use std::process::{Command, Stdio};
use std::time::Duration;

const IRQ_MASK: u32 = 0xffff_000c;
const IRQ_ACK: u32 = 0xffff_0014;

#[test]
fn pio_holds_complete_frames_and_reports_receive_and_transmit_interrupts() {
    let mut board = Board::new(16 << 20, &[]).unwrap();
    let read = |board: &mut Board, offset| board.read(ETHERNET + offset, Width::Word, Mode::User);
    let write = |board: &mut Board, offset, value| {
        board.write(ETHERNET + offset, Width::Word, value, Mode::User)
    };
    assert!(read(&mut board, 0).is_err());
    assert!(board.write(IRQ_MASK, Width::Word, ETHERNET_IRQ, Mode::Kernel).is_err());
    board.attach_ethernet();
    assert_eq!(read(&mut board, 0).unwrap(), 1);
    assert!(board.read(ETHERNET + 4, Width::Half, Mode::User).is_err());
    board.write(IRQ_MASK, Width::Word, ETHERNET_IRQ, Mode::Kernel).unwrap();
    write(&mut board, 20, 3).unwrap();

    assert!(!board.receive_ethernet(&[1; ETHERNET_FRAME_MAX + 1]));
    assert!(board.receive_ethernet(&[0x5a; ETHERNET_FRAME_MAX]));
    assert!(!board.receive_ethernet(&[1; 14]));
    assert_eq!(read(&mut board, 4).unwrap(), ETHERNET_FRAME_MAX as u32);
    assert_eq!(read(&mut board, 0x100 + 1512).unwrap(), 0x0000_5a5a);
    assert!(read(&mut board, 0x100 + 1516).is_err());
    assert_eq!(board.pending(), ETHERNET_IRQ);
    board.write(IRQ_ACK, Width::Word, ETHERNET_IRQ, Mode::Kernel).unwrap();
    assert_eq!(board.pending(), ETHERNET_IRQ);
    write(&mut board, 8, 1).unwrap();
    assert_eq!(board.pending(), 0);

    assert!(write(&mut board, 16, 13).is_err());
    assert_eq!(board.ethernet_transmit(), None);
    write(&mut board, 0x800, 0x4433_2211).unwrap();
    write(&mut board, 16, 14).unwrap();
    assert!(write(&mut board, 0x800, 0).is_err());
    assert!(write(&mut board, 16, 15).is_err());
    assert_eq!(board.ethernet_transmit().unwrap(), b"\x11\x22\x33\x44\0\0\0\0\0\0\0\0\0\0");
    board.complete_ethernet_transmit();
    assert_eq!(read(&mut board, 12).unwrap(), 0);
    assert_eq!(board.pending(), ETHERNET_IRQ);
    write(&mut board, 24, 2).unwrap();
    assert_eq!(board.pending(), 0);
}

#[test]
fn guest_ethernet_mmio_exchanges_complete_frames_over_udp() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let address = peer.local_addr().unwrap().to_string();
    let kernel = assemble(
        "
        LI B,0xffff7000
        LI C,0xffff0000
        ADDI A,ZERO,32
        STW A,[C+12]
        ADDI A,ZERO,1
        STW A,[B+20]
        LI A,0x44332211
        STW A,[B+0x800]
        ADDI A,ZERO,14
        STW A,[B+16]
        wait:
        LDW A,[B+4]
        BNE A,ZERO,reply
        WFI
        JMP wait
        reply:
        LDW X,[B+0x100]
        STW X,[B+0x800]
        LDW X,[B+0x104]
        STW X,[B+0x804]
        LDW X,[B+0x108]
        STW X,[B+0x808]
        LDW X,[B+0x10c]
        STW X,[B+0x80c]
        STW A,[B+16]
        HALT
        ",
    ).unwrap();
    let path = std::env::temp_dir().join(format!("dcpu32-ethernet-{}.bin", std::process::id()));
    std::fs::write(&path, kernel).unwrap();
    let mut emulator = Command::new(env!("CARGO_BIN_EXE_dcpu32"))
        .arg("run").arg(&path)
        .args(["100000", "--ram-mib", "16", "--ethernet", "127.0.0.1:0", &address])
        .stdout(Stdio::null()).stderr(Stdio::piped())
        .spawn().unwrap();
    let result = (|| -> std::io::Result<_> {
        let mut frame = [0; 32];
        let (size, guest) = peer.recv_from(&mut frame)?;
        let initial = frame[..size].to_vec();
        peer.send_to(&[9; ETHERNET_FRAME_MAX + 1], guest)?;
        let reply = [0x6a; 15];
        peer.send_to(&reply, guest)?;
        let (size, _) = peer.recv_from(&mut frame)?;
        Ok((initial, frame[..size].to_vec()))
    })();
    if result.is_err() {
        let _ = emulator.kill();
    }
    let status = emulator.wait_with_output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(status.status.success(), "{}", String::from_utf8_lossy(&status.stderr));
    let (initial, echoed) = result.unwrap();
    assert_eq!(initial, b"\x11\x22\x33\x44\0\0\0\0\0\0\0\0\0\0");
    assert_eq!(echoed, [0x6a; 15]);
}
