//! Process protocol shared by libc's wordexp and the sh expansion adapter.

pub const HELPER_OPTION: &[u8] = b"--wordexp";
pub const NO_COMMAND: u8 = 1;
pub const REQUIRE_DEFINED: u8 = 2;

pub const BADCHAR: i32 = 1;
pub const BADVAL: i32 = 2;
pub const CMDSUB: i32 = 3;
pub const NOSPACE: i32 = 4;
pub const SYNTAX: i32 = 5;

// An output word is terminated by NUL, including an empty word.
pub const MAX_WORDS: usize = 128;
pub const MAX_BYTES: usize = 4096;
pub const MAX_PAYLOAD: usize = MAX_BYTES + MAX_WORDS;
