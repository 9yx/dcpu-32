use dcpu32::board::{Board, FileDisk, MemoryDisk, Sector, SectorStore, UartFrame, UartOutput, DEFAULT_RAM, ENTROPY};
use dcpu32::ports::{Bus, Mode, Width};
use std::io;

const IRQ: u32 = 0xffff0000;
const TIMER: u32 = IRQ + 0x1000;
const UART: u32 = IRQ + 0x2000;
const PIO: u32 = IRQ + 0x3000;
fn read(board: &mut Board, addr: u32) -> u32 {
    board.read(addr, Width::Word, Mode::Kernel).unwrap()
}
fn write(board: &mut Board, addr: u32, value: u32) {
    board.write(addr, Width::Word, value, Mode::Kernel).unwrap()
}
fn board() -> Board {
    Board::new(16 << 20, &[]).unwrap()
}

#[test]
fn boot_ram_and_bus_boundaries() {
    assert!(Board::new((16 << 20) - 1, &[]).is_err());
    assert!(Board::new((16 << 20) + 1, &[]).is_err());
    assert!(Board::new((1 << 30) + 4096, &[]).is_err());
    assert!(Board::new(16 << 20, &vec![0; (16 << 20) + 1]).is_err());
    let mut b = Board::new(DEFAULT_RAM, &[0x12, 0x34, 0x56, 0x78]).unwrap();
    assert_eq!(b.ram_word(0), Some(0x78563412));
    assert_eq!(b.ram_word(4), Some(0));
    assert_eq!(b.ram_word(IRQ), None);
    assert_eq!(read(&mut b, IRQ), 1);
    assert_eq!(read(&mut b, IRQ + 4), 0x04000000);
    assert_eq!(b.pending(), 0);
    let last = b.ram_size() as u32 - 1;
    b.write(last, Width::Byte, 0x1ff, Mode::User).unwrap();
    assert!(b.write(last, Width::Half, 0, Mode::Kernel).is_err());
    assert_eq!(b.read(last, Width::Byte, Mode::User).unwrap(), 255);
    assert!(b.read(last + 1, Width::Byte, Mode::Kernel).is_err());
    b.write(2, Width::Half, 0xabcd, Mode::Kernel).unwrap();
    assert_eq!(b.ram_word(0), Some(0xabcd3412));
    assert!(b.write(IRQ + 12, Width::Word, 7, Mode::User).is_err());
    assert_eq!(read(&mut b, IRQ + 12), 0);
    assert!(b.write(IRQ + 12, Width::Word, 9, Mode::Kernel).is_err());
    assert!(b.read(0xffff_4000, Width::Word, Mode::Kernel).is_err());
}

#[test]
fn timer_snapshot_expiry_cancel_rearm_and_wrap() {
    let epoch = 0x0123_4567_89ab_cdef;
    let mut b = board().with_realtime_epoch(epoch);
    assert_eq!(read(&mut b, TIMER + 24), epoch as u32);
    assert_eq!(read(&mut b, TIMER + 28), (epoch >> 32) as u32);
    assert!(b.read(TIMER + 24, Width::Word, Mode::User).is_err());
    assert!(b.write(TIMER + 28, Width::Word, 0, Mode::Kernel).is_err());
    write(&mut b, IRQ + 12, 1);
    write(&mut b, TIMER + 8, 2);
    write(&mut b, TIMER + 16, 1);
    write(&mut b, TIMER + 8, 17);
    b.tick(1);
    assert_eq!(read(&mut b, TIMER + 20), 1);
    assert_eq!(b.pending(), 0);
    b.tick(1);
    assert_eq!(read(&mut b, TIMER + 20), 2);
    assert_eq!(b.pending(), 1);
    write(&mut b, IRQ + 20, 1);
    assert_eq!(b.pending(), 0);
    b.tick(0xffff_fffd);
    assert_eq!(read(&mut b, TIMER), 0xffff_ffff);
    b.tick(1);
    assert_eq!(read(&mut b, TIMER + 4), 0);
    assert_eq!(read(&mut b, TIMER), 0);
    assert_eq!(read(&mut b, TIMER + 4), 1);
    write(&mut b, TIMER + 8, u32::MAX);
    write(&mut b, TIMER + 12, u32::MAX);
    write(&mut b, TIMER + 16, 1);
    b.tick(u64::MAX);
    assert_eq!(b.pending(), 1);
    assert_eq!(read(&mut b, TIMER), 0xffff_ffff);
    assert_eq!(read(&mut b, TIMER + 4), 0);
    write(&mut b, TIMER + 16, 2);
    assert_eq!(read(&mut b, TIMER + 20), 0);
    write(&mut b, TIMER + 8, 0);
    write(&mut b, TIMER + 12, 0);
    write(&mut b, TIMER + 16, 1);
    assert_eq!(b.pending(), 1);
    write(&mut b, TIMER + 16, 3);
    assert_eq!(b.pending(), 0);
    assert_eq!(read(&mut b, TIMER + 24), epoch as u32);
    assert_eq!(read(&mut b, TIMER + 28), (epoch >> 32) as u32);
}

#[test]
fn uart_is_fifo_with_non_destructive_invalid_access_and_level_irq() {
    let mut b = board();
    b.receive(0);
    b.receive(255);
    write(&mut b, IRQ + 12, 2);
    write(&mut b, UART + 12, 1);
    write(&mut b, IRQ + 20, 2);
    assert_eq!(b.pending(), 2);
    assert_eq!(b.ram_word(UART), None);
    assert!(b.read(UART, Width::Byte, Mode::User).is_err());
    assert!(b.read(UART + 1, Width::Word, Mode::User).is_err());
    assert_eq!(b.read(UART, Width::Word, Mode::User).unwrap(), 0);
    assert_eq!(b.pending(), 2);
    assert_eq!(read(&mut b, UART), 255);
    assert_eq!(b.pending(), 0);
    assert_eq!(read(&mut b, UART), u32::MAX);
    for _ in 0..256 {
        b.receive(7);
    }
    b.receive(8);
    assert_eq!(read(&mut b, UART + 8), 7);
    assert!(b.write(UART + 16, Width::Word, 8, Mode::User).is_err());
    assert_eq!(read(&mut b, UART + 8), 7);
    write(&mut b, UART + 16, 1);
    assert_eq!(read(&mut b, UART + 8), 3);
    for _ in 0..256 {
        assert_eq!(read(&mut b, UART), 7);
    }
    assert_eq!(b.pending(), 0);
    assert!(b.write(UART + 4, Width::Word, 256, Mode::User).is_err());
    write(&mut b, UART + 4, 65);
    assert_eq!(b.take_output(), [65]);
    assert!(b.take_output().is_empty());
}

#[test]
fn uart_sampled_frames_check_enabled_parity_and_the_first_stop_bit() {
    let mut b = board();
    // 7 data bits, even parity, two transmitted stop bits.
    write(&mut b, UART + 0x28, 0x0c1e);
    let data = u16::from(b'A') << 1; // A has two set bits.
    b.receive_uart_frame(data | (1 << 9));
    assert_eq!(read(&mut b, UART + 8), 3);
    assert_eq!(read(&mut b, UART), u32::from(b'A'));

    b.receive_uart_frame(data | (1 << 8));
    assert_eq!(read(&mut b, UART + 8), 27);
    write(&mut b, UART + 16, 6);
    assert_eq!(read(&mut b, UART), u32::from(b'A'));
    assert_eq!(read(&mut b, UART + 8), 2);

    b.receive_uart_frame(0);
    assert_eq!(read(&mut b, UART + 0x1c), 0x100);
    assert_eq!(read(&mut b, UART + 0x1c), 0);
    assert_eq!(read(&mut b, UART), u32::MAX);
}

#[test]
fn uart_output_keeps_frame_timing_and_break_order_across_register_changes() {
    let mut b = board();
    write(&mut b, UART + 0x28, 0x0c1e);
    write(&mut b, UART + 4, 0xc1);
    write(&mut b, UART + 0x14, 1);
    write(&mut b, UART + 0x14, 1);
    write(&mut b, UART + 0x28, 0x5d04);
    write(&mut b, UART + 4, 0xff);
    write(&mut b, UART + 0x14, 0);
    assert_eq!(
        b.take_uart_output(),
        [
            UartOutput::Frame(UartFrame { data: b'A', bits: 0x682, half_bits: 22, divisor: 12 }),
            UartOutput::Break(true),
            UartOutput::Frame(UartFrame { data: 0x1f, bits: 0xfe, half_bits: 15, divisor: 93 }),
            UartOutput::Break(false),
        ]
    );
    assert!(b.take_output().is_empty());
    write(&mut b, UART + 4, 0x41);
    assert_eq!(b.take_output(), [1]);
    assert!(b.take_uart_output().is_empty());
}

#[test]
fn disk_pio_window_endian_status_and_error_precedence() {
    let mut b = board();
    assert!(MemoryDisk::new(vec![], false).is_err());
    assert!(MemoryDisk::new(vec![0; 513], true).is_err());
    write(&mut b, PIO + 8, 1);
    assert_eq!(read(&mut b, PIO), 0);
    assert_eq!(read(&mut b, PIO + 16), 1);
    assert_eq!(read(&mut b, PIO + 12), 4);
    let mut b = board();
    b.attach_disk(Box::new(MemoryDisk::new(vec![0; 512], false).unwrap()))
        .unwrap();
    write(&mut b, IRQ + 12, 4);
    write(&mut b, PIO + 0x200, 0x44332211);
    write(&mut b, PIO + 0x3fc, 0x88776655);
    write(&mut b, PIO + 8, 2);
    assert_eq!(read(&mut b, PIO + 12), 5);
    assert!(b.write(PIO + 8, Width::Word, 1, Mode::Kernel).is_err());
    assert_eq!(b.pending(), 0);
    write(&mut b, PIO + 20, 1);
    assert_eq!(b.pending(), 4);
    write(&mut b, IRQ + 20, 4);
    write(&mut b, PIO + 0x200, 0);
    write(&mut b, PIO + 0x3fc, 0);
    write(&mut b, PIO + 8, 1);
    assert_eq!(read(&mut b, PIO + 0x200), 0x44332211);
    assert_eq!(read(&mut b, PIO + 0x3fc), 0x88776655);
    write(&mut b, PIO + 24, 1);
    write(&mut b, PIO + 4, u32::MAX);
    write(&mut b, PIO + 8, 1);
    assert_eq!(read(&mut b, PIO + 16), 2);
    assert_eq!(read(&mut b, PIO + 0x200), 0x44332211);

    let mut ro = board();
    ro.attach_disk(Box::new(MemoryDisk::new(vec![0; 512], true).unwrap()))
        .unwrap();
    write(&mut ro, PIO + 4, 1);
    write(&mut ro, PIO + 8, 2);
    assert_eq!(read(&mut ro, PIO + 16), 2);
    write(&mut ro, PIO + 24, 1);
    write(&mut ro, PIO + 4, 0);
    write(&mut ro, PIO + 8, 2);
    assert_eq!(read(&mut ro, PIO + 16), 3);
}

struct FaultyDisk;
impl SectorStore for FaultyDisk {
    fn sectors(&self) -> u64 {
        1
    }
    fn read_only(&self) -> bool {
        false
    }
    fn read_sector(&mut self, _: u64) -> io::Result<Sector> {
        Err(io::Error::other("media fault"))
    }
    fn write_sector(&mut self, _: u64, _: &Sector) -> io::Result<()> {
        Err(io::Error::other("media fault"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("media fault"))
    }
}

#[test]
fn adapter_failure_preserves_window_and_exposes_result_four() {
    let mut b = board();
    b.attach_disk(Box::new(FaultyDisk)).unwrap();
    write(&mut b, PIO + 0x200, 42);
    for cmd in [1, 2, 3] {
        write(&mut b, PIO + 8, cmd);
        assert_eq!(read(&mut b, PIO + 16), 4);
        assert_eq!(read(&mut b, PIO + 12), 5);
        write(&mut b, PIO + 24, 1);
        assert_eq!(read(&mut b, PIO + 16), 4);
        assert_eq!(read(&mut b, PIO + 0x200), 42);
    }
}

#[test]
fn file_disk_validates_persists_and_reopens() {
    use std::fs;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::time::{SystemTime, UNIX_EPOCH};
    const HIGH_LBA: u64 = (1 << 32) + 1;
    const SECTOR_BYTES: u64 = 512;

    fn read_high_sector(path: &std::path::Path) -> Sector {
        let mut file = fs::File::open(path).unwrap();
        file.seek(SeekFrom::Start(HIGH_LBA * SECTOR_BYTES)).unwrap();
        let mut data = [0; 512];
        file.read_exact(&mut data).unwrap();
        data
    }

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("dcpu32-test-{}-{nanos}.img", std::process::id()));
    let mut input = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    input.set_len((HIGH_LBA + 1) * SECTOR_BYTES).unwrap();
    input.seek(SeekFrom::Start(SECTOR_BYTES)).unwrap();
    input.write_all(&[0x33; 512]).unwrap();
    drop(input);
    let mut b = board();
    b.attach_disk(Box::new(FileDisk::open(&path, false).unwrap()))
        .unwrap();
    write(&mut b, PIO + 4, 1);
    write(&mut b, PIO + 32, 1);
    for offset in (0x200..=0x3fc).step_by(4) {
        write(&mut b, PIO + offset, 0x5a5a5a5a);
    }
    write(&mut b, PIO + 8, 2);
    assert_eq!(read(&mut b, PIO + 16), 0);
    assert_eq!(read_high_sector(&path), [0; 512]);
    assert!(b.write(PIO + 8, Width::Word, 3, Mode::Kernel).is_err());
    write(&mut b, PIO + 24, 1);
    write(&mut b, PIO + 4, u32::MAX);
    write(&mut b, PIO + 8, 3);
    assert_eq!(read(&mut b, PIO + 16), 0);
    assert_eq!(read(&mut b, PIO + 12), 5);
    assert_eq!(read(&mut b, PIO + 0x200), 0x5a5a5a5a);
    assert_eq!(read_high_sector(&path), [0x5a; 512]);
    assert!(FileDisk::open(&path, true).is_err());
    drop(b);
    let mut ro = FileDisk::open(&path, true).unwrap();
    assert_eq!(ro.read_sector(0).unwrap(), [0; 512]);
    assert_eq!(ro.read_sector(1).unwrap(), [0x33; 512]);
    assert_eq!(ro.read_sector(HIGH_LBA).unwrap(), [0x5a; 512]);
    assert!(ro.write_sector(HIGH_LBA, &[0; 512]).is_err());
    fs::remove_file(path).unwrap();
}

#[test]
fn entropy_is_an_atomic_read_only_word() {
    let mut board = board();
    assert!(board.read(ENTROPY, Width::Byte, Mode::User).is_err());
    assert!(board.read(ENTROPY + 1, Width::Word, Mode::User).is_err());
    assert!(board.read(ENTROPY + 4, Width::Word, Mode::Kernel).is_err());
    assert!(board.write(ENTROPY, Width::Word, u32::MAX, Mode::Kernel).is_err());
    assert!(board.write(ENTROPY, Width::Word, u32::MAX, Mode::User).is_err());
    assert_eq!(board.ram_word(ENTROPY), None);
    for mode in [Mode::Kernel, Mode::User] {
        let word = board.read(ENTROPY, Width::Word, mode).unwrap();
        assert_eq!(word & 0xff00_0000, 0x8000_0000);
    }
}
