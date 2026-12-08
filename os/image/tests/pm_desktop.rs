//! Headless check of the native desktop image.

use dcpu32_adapters::{
    board::{Board, FileDisk},
    hgc::Intensity,
};
use dcpu32_application::runtime::Machine;

const FONT: &[u8; 256 * 14] = include_bytes!("../../../crates/hgc/assets/mda9.f14");
const ACTIONS: (u16, u16) = (241, 294);
const CAPTION: (u16, u16) = (48, 73);

struct Desktop {
    machine: Machine<Board>,
    output: Vec<u8>,
}

impl Desktop {
    fn run(&mut self, chunks: usize) {
        for _ in 0..chunks {
            self.machine.bus.tick(32);
            self.machine.run(2048);
            self.output.extend(self.machine.bus.take_output());
        }
    }

    fn click(&mut self, (x, y): (u16, u16)) {
        assert!(self.machine.bus.receive_pointer(x, y, 1, 1));
        self.run(128);
        assert!(self.machine.bus.receive_pointer(x, y, 2, 0));
        self.run(128);
    }

    fn label(&self, label: &[u8], (top, bottom): (u16, u16), (left, right): (u16, u16)) -> Option<(u16, u16)> {
        let hgc = self.machine.bus.hgc().unwrap();
        if !hgc.video_enabled() { return None; }
        let frame = hgc.frame();
        if (frame.width, frame.height) != (720, 348) { return None; }
        let width = label.len() as u16 * 8;
        let pixel = |x, y| frame.pixels[usize::from(y) * frame.width + usize::from(x)];
        // Recognize the system font inside the indicated control band.
        // Compare with the local background so highlighting still matches.
        for y in top..bottom {
            for x in left..=right - width {
                let background: Intensity = pixel(x, y);
                let matches = label.iter().enumerate().all(|(i, &character)| {
                    let glyph = usize::from(character) * 14;
                    (2..11).all(|row| {
                        let bits = FONT[glyph + row as usize];
                        (0..8).all(|column| {
                            (pixel(x + i as u16 * 8 + column, y + row) != background)
                                == (bits & (0x80 >> column) != 0)
                        })
                    })
                });
                if matches { return Some((x + width / 2, y + 7)); }
            }
        }
        None
    }

    fn wait_label(&mut self, label: &[u8], rows: (u16, u16), columns: (u16, u16)) -> (u16, u16) {
        for _ in 0..700 {
            self.run(2_048);
            if let Some(position) = self.label(label, rows, columns) { return position; }
        }
        panic!("missing {}: {}", String::from_utf8_lossy(label), String::from_utf8_lossy(&self.output));
    }

    fn caption(&mut self, label: &[u8]) {
        self.wait_label(label, CAPTION, (59, 660));
    }

    fn wait_gpu_mirror(&mut self) {
        if self.machine.bus.virtio_gpu().is_none() {
            return;
        }
        // A CPU slice can end after the Hercules write and before GPU flush.
        for _ in 0..32 {
            let gpu = self.machine.bus.virtio_gpu().unwrap();
            let hgc = self.machine.bus.hgc().unwrap().frame();
            let matches = gpu.scanout_size() == Some((720, 348))
                && hgc.pixels.chunks_exact(720).enumerate().all(|(y, row)| {
                    let start = y * 2560 * 4;
                    row.iter().enumerate().all(|(x, expected)| {
                        let rgb = &gpu.screen()[start + 4 * x..start + 4 * x + 3];
                        let lit = if *expected == Intensity::Off { 0 } else { 255 };
                        rgb == [lit; 3]
                    })
                });
            if matches {
                return;
            }
            self.run(512);
        }
        panic!("GPU never presented the current Hercules composition");
    }
}

fn boot(program: &str, gpu: bool) -> Desktop {
    let directory = std::path::PathBuf::from(std::env::var_os("DCPU32_PM_DESKTOP_IMAGES").unwrap());
    let image = std::fs::read(directory.join(format!("{program}.bin"))).unwrap();
    let mut board = Board::new(if gpu { 64 << 20 } else { 40 << 20 }, &image).unwrap();
    if gpu { board.attach_virtio_gpu(); }
    board.attach_hgc();
    board.attach_disk(Box::new(FileDisk::open(directory.join("desktop.ustar"), true).unwrap())).unwrap();
    Desktop { machine: Machine::new(board, true), output: Vec::new() }
}

fn open_and_close_starter(desktop: &mut Desktop) {
    let starter = desktop.wait_label(b"Starter", ACTIONS, (59, 660));
    let before = std::time::Instant::now();
    desktop.click(starter);
    desktop.caption(b"Program and arguments");
    desktop.wait_label(b"Launch", ACTIONS, (59, 360));
    let close = desktop.wait_label(b"Close", ACTIONS, (360, 660));
    eprintln!("Starter drawn after {:?}", before.elapsed());
    desktop.wait_gpu_mirror();
    desktop.click(close);
    desktop.wait_label(b"Starter", ACTIONS, (59, 660));
    desktop.wait_gpu_mirror();
}

#[test]
#[ignore = "requires make -C os pm-desktop-check"]
fn desktop_launches_program_starter() {
    open_and_close_starter(&mut boot("desktop", false));
}

#[test]
#[ignore = "requires make -C os pm-desktop-check"]
fn desktop_mirrors_to_virtio_gpu() {
    open_and_close_starter(&mut boot("desktop", true));
}

#[test]
#[ignore = "requires make -C os pm-desktop-check"]
fn file_manager_opens_the_requested_directory() {
    boot("pmfile", false).caption(b"/tmp");
}

#[test]
#[ignore = "requires make -C os pm-desktop-check"]
fn control_panel_opens_session_settings() {
    boot("pmcpl", false).caption(b"Session input settings");
}

#[test]
#[ignore = "requires make -C os pm-desktop-check"]
fn print_queue_opens_its_private_directory() {
    boot("pmspool", false).caption(b"IBM_Q_STD file to submit");
}
