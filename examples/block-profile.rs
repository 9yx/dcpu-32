//! Count executed instruction sequences for the profile-transfer experiment.
use dcpu32::{
    board::{Board, FileDisk},
    cpu::{ends_block, Cpu, RunState, Step},
    isa::Op,
    ports::Mode,
};
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::io::{self, BufWriter, Write};

#[derive(Default)]
struct Profile {
    // Training and evaluation use the same cuts: page, control flow, trap, or phase.
    counts: BTreeMap<(bool, bool, u32), BTreeMap<Vec<u32>, u64>>,
    start: u32,
    kernel: bool,
    work: bool,
    words: Vec<u32>,
}

impl Profile {
    fn finish(&mut self) {
        if self.words.is_empty() {
            return;
        }
        let variants = self.counts.entry((self.work, self.kernel, self.start)).or_default();
        if let Some(count) = variants.get_mut(self.words.as_slice()) {
            *count += 1;
        } else {
            variants.insert(self.words.clone(), 1);
        }
        self.words.clear();
    }

    fn observe(&mut self, mode: Mode, pc: u32, word: u32, op: Op) {
        if self.words.is_empty() {
            self.start = pc;
            self.kernel = mode == Mode::Kernel;
        }
        self.words.push(word);
        if pc & 4095 == 4092 || ends_block(op) {
            self.finish();
        }
    }

    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        for (&(work, kernel, pc), variants) in &self.counts {
            for (words, count) in variants {
                let phase = if work { "work" } else { "boot" };
                let mode = if kernel { "K" } else { "U" };
                write!(out, "{phase} {mode} {pc:x} ")?;
                for word in words {
                    write!(out, "{word:08x}")?;
                }
                writeln!(out, " {count}")?;
            }
        }
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [image, disk, boundary, command, output] = args.as_slice() else {
        return Err("usage: block-profile IMAGE DISK BOOT_STEPS COMMAND_FILE OUTPUT".into());
    };
    let boundary: u64 = boundary.to_str().ok_or("invalid step count")?.parse()?;
    let input = fs::read(command)?;
    let mut board = Board::new(16 << 20, &fs::read(image)?)?;
    board.attach_disk(Box::new(FileDisk::open(disk, true)?))?;
    let mut cpu = Cpu::new(true);
    let mut profile = Profile::default();
    let mut steps = 0;
    let mut retired = 0;
    while steps < 4_000_000_000u64 {
        if steps == boundary {
            profile.finish();
            profile.work = true;
            for &byte in &input {
                board.receive(byte);
            }
        }
        match cpu.step_observed(&mut board, |mode, pc, word, op| profile.observe(mode, pc, word, op)) {
            Step::Idle => break,
            Step::Retired => retired += 1,
            Step::Exception => profile.finish(),
        }
        steps += 1;
    }
    profile.finish();
    io::stdout().write_all(&board.take_output())?;
    eprintln!("{:?} steps={steps} retired={retired}", cpu.state.run);
    if cpu.state.run != RunState::Halted || !profile.work {
        return Err("guest failed to reach HALT after command injection".into());
    }
    let mut out = BufWriter::new(fs::File::create(output)?);
    profile.write(&mut out)?;
    out.flush()?;
    Ok(())
}
