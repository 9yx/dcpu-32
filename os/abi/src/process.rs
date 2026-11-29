//! Bounded process status snapshot shared by the kernel and guest.
use crate::{BOOT_SERVICES, IO_BUFFER_MAX, MAX_TASKS};

pub const SNAPSHOT: u32 = 68;
pub const NAME_BYTES: usize = 32;
pub type CommandName = [u8; NAME_BYTES];
pub const BOOT_NAMES: u32 = BOOT_SERVICES + 4;
pub const RECORD_BYTES: usize = 48 + NAME_BYTES;
const _: () = assert!(MAX_TASKS * RECORD_BYTES <= IO_BUFFER_MAX);

pub fn command_name(bytes: &[u8]) -> CommandName {
    let length = bytes.iter().take(NAME_BYTES).take_while(|&&byte| byte != 0).count();
    let mut name = [0; NAME_BYTES];
    name[..length].copy_from_slice(&bytes[..length]);
    name
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessStatus {
    pub pid: u32,
    pub parent: u32,
    pub pgid: u32,
    pub sid: u32,
    pub uid: u32,
    pub euid: u32,
    pub nice: i32,
    pub state: u8,
    pub console: bool,
    pub elapsed_us: u64,
    pub cpu_us: u64,
    pub command: CommandName,
}

impl ProcessStatus {
    pub const EMPTY: Self = Self {
        pid: 0, parent: 0, pgid: 0, sid: 0, uid: 0, euid: 0, nice: 0,
        state: 0, console: false, elapsed_us: 0, cpu_us: 0, command: [0; NAME_BYTES],
    };

    pub fn encode(self, output: &mut [u8; RECORD_BYTES]) {
        let words = [
            self.pid, self.parent, self.pgid, self.sid, self.uid, self.euid, self.nice as u32,
            u32::from(self.state) | (u32::from(self.console) << 8),
        ];
        for (bytes, word) in output.chunks_exact_mut(4).zip(words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        output[32..40].copy_from_slice(&self.elapsed_us.to_le_bytes());
        output[40..48].copy_from_slice(&self.cpu_us.to_le_bytes());
        output[48..].copy_from_slice(&self.command);
    }

    pub fn decode(input: &[u8; RECORD_BYTES]) -> Self {
        let word = |offset| u32::from_le_bytes(input[offset..offset + 4].try_into().unwrap());
        let micros = |offset| u64::from_le_bytes(input[offset..offset + 8].try_into().unwrap());
        Self {
            pid: word(0), parent: word(4), pgid: word(8), sid: word(12),
            uid: word(16), euid: word(20), nice: word(24) as i32,
            state: input[28], console: input[29] != 0,
            elapsed_us: micros(32), cpu_us: micros(40),
            command: input[48..].try_into().unwrap(),
        }
    }
}
