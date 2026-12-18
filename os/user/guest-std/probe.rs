#![cfg_attr(not(app_fixture), feature(restricted_std), no_main)]

#[cfg(not(app_fixture))]
mod runtime;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, Write};

#[cfg(app_fixture)]
mod fs_check;
#[cfg(app_fixture)]
mod thread_check;
fn main() {
    #[cfg(app_fixture)]
    {
        thread_check::check();
        let dir = "/tmp/fs-check";
        fs::create_dir(dir).unwrap();
        fs_check::check(dir).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    let path = "/tmp/rust-std";
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let data = String::from("hello from std");
    file.write_all(data.as_bytes()).unwrap();
    let mut alias = file.try_clone().unwrap();
    alias.rewind().unwrap();
    let mut result = String::new();
    file.read_to_string(&mut result).unwrap();
    assert_eq!(data, result);
    drop(alias);
    drop(file);
    fs::remove_file(path).unwrap();
    assert_eq!(File::open(path).unwrap_err().kind(), ErrorKind::NotFound);
    println!("guest std ok");
}

#[cfg(target_arch = "dcpu32")]
#[no_mangle]
pub extern "C" fn _start() -> ! {
    main();
    dcpu32_user::exit(0)
}

#[cfg(all(target_arch = "aarch64", not(app_fixture)))]
mod tablet;
