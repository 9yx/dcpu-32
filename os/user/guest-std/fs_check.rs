//! Exercise the same std file operations in QEMU and the signed app.
use std::{
    fs,
    io::{self, ErrorKind, Write},
    path::Path,
};

pub fn check(dir: &str) -> io::Result<()> {
    let dir = Path::new(dir);
    assert!(fs::metadata(dir)?.is_dir());
    let path = dir.join("данные");
    assert!(!path.try_exists()?);
    let mut file = fs::File::create(&path)?;
    file.write_all(b"12345")?;
    file.sync_data()?;
    assert_eq!(file.metadata()?.len(), 5);
    file.set_len(3)?;
    file.sync_all()?;
    assert_eq!(fs::read(&path)?, b"123");
    assert_eq!(
        file.set_len(u64::MAX).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    let meta = fs::symlink_metadata(&path)?;
    assert!(meta.is_file() && !meta.is_symlink());
    meta.accessed()?;
    meta.modified()?;
    let original = meta.permissions();
    let mut permissions = original.clone();
    permissions.set_readonly(true);
    file.set_permissions(permissions)?;
    assert!(fs::metadata(&path)?.permissions().readonly());
    fs::set_permissions(&path, original)?;
    drop(file);
    let mut entries = fs::read_dir(dir)?;
    let entry = entries.next().unwrap()?;
    assert!(entries.next().is_none());
    drop(entries);
    assert_eq!(entry.path(), path);
    assert_eq!(entry.file_name(), "данные");
    let moved = dir.with_extension("moved");
    fs::rename(dir, &moved)?;
    assert!(entry.file_type()?.is_file());
    assert_eq!(entry.metadata()?.len(), 3);
    drop(entry);
    fs::rename(moved, dir)?;
    let copy = dir.join("copy");
    assert_eq!(fs::copy(&path, &copy)?, 3);
    assert_eq!(fs::read(&copy)?, b"123");
    fs::remove_file(copy)?;
    fs::remove_file(path)?;
    assert!(fs::read_dir(dir)?.next().is_none());
    assert_eq!(
        fs::metadata("a\0b").unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    Ok(())
}
