//! Verify a host export through the ordinary guest POSIX namespace.
#![no_std]
#![no_main]

use dcpu32_user::{
    close, dirent::DirEntry, open, read, read_dir, stat, write, O_DIRECTORY, O_RDONLY, O_WRONLY,
};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let file = b"/mnt/host/hello.txt";
    let content = b"hello from host\n";
    assert_eq!(stat(file).unwrap().st_size, content.len() as i64);
    let fd = open(file, O_RDONLY).unwrap();
    let mut buffer = [0; 32];
    assert_eq!(read(fd, &mut buffer), Ok(content.len()));
    assert_eq!(&buffer[..content.len()], content);
    close(fd).unwrap();
    assert!(open(file, O_WRONLY).is_err());
    let dir = open(b"/mnt/host", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entry = [DirEntry::EMPTY; 1];
    let mut found = false;
    while read_dir(dir, &mut entry, 0).unwrap() == 1 {
        found |= entry[0].name() == b"hello.txt";
    }
    assert!(found);
    close(dir).unwrap();
    let result = b"POSIX over VirtIO-9p ok\n";
    i32::from(write(1, result) != Ok(result.len()))
}
