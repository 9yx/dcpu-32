//! An ordinary Rust binary. No project imports, custom allocator or entry point.
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, Write};
use std::process::{self, Command, ExitCode};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod fs_check;
mod thread_check;
fn main() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "child") {
        assert_eq!(args, ["child", "two words", ""]);
        assert_eq!(env::var("STD_TEST").as_deref(), Ok("value"));
        assert!(process::id() > 1);
        return Ok(ExitCode::from(37));
    }
    if args == ["exit"] {
        process::exit(19);
    }
    assert_eq!(args, ["check"]);
    thread_check::check();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(5));
        tx.send(42).unwrap();
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)), Ok(42));
    worker.join().unwrap();
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(10));
    assert!(start.elapsed() >= Duration::from_millis(10));
    assert!(SystemTime::now() > UNIX_EPOCH);

    let dir = format!("/tmp/std-{}", process::id());
    fs::create_dir(&dir)?;
    fs_check::check(&dir)?;
    let path = format!("{dir}/sample");
    let renamed = format!("{dir}/renamed");
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)?;
    let message = "Rust std через 9P".repeat(4);
    file.write_all(message.as_bytes())?;
    file.try_clone()?.rewind()?;
    let mut data = String::new();
    file.read_to_string(&mut data)?;
    assert_eq!(data, message);
    drop(file);
    fs::rename(&path, &renamed)?;
    assert_eq!(File::open(&path).unwrap_err().kind(), ErrorKind::NotFound);
    fs::remove_file(renamed)?;
    fs::remove_dir(dir)?;

    let mut child = Command::new("/data/bin/stdprobe")
        .args(["child", "two words", ""])
        .env("STD_TEST", "value")
        .spawn()?;
    let status = child.wait()?;
    assert_eq!(status.code(), Some(37));
    assert_eq!(child.try_wait()?, Some(status));
    assert_eq!(child.wait()?, status);
    assert!(!Command::new("false").status()?.success());
    let exit = Command::new("/data/bin/stdprobe").arg("exit").status()?;
    assert_eq!(exit.code(), Some(19));
    let mut sleeper = Command::new("sleep").arg("5").spawn()?;
    assert_eq!(sleeper.try_wait()?, None);
    sleeper.kill()?;
    assert_eq!(sleeper.wait()?.code(), None);
    assert_eq!(
        Command::new("true").output().unwrap_err().kind(),
        ErrorKind::Unsupported
    );
    println!("std main fs env time process threads ok");
    Ok(ExitCode::SUCCESS)
}
