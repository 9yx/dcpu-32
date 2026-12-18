use dcpu32_user as os;

pub fn open(path: &[u8], options: [bool; 6]) -> Result<i32, u32> {
    let [read, write, append, truncate, create, exclusive] = options;
    let mut flags = match (read, write || append) {
        (true, true) => os::O_RDWR,
        (false, true) => os::O_WRONLY,
        (true, false) if !(create || truncate || exclusive) => os::O_RDONLY,
        _ => return Err(os::EINVAL),
    };
    if path.contains(&0) || (append && truncate && !exclusive) {
        return Err(os::EINVAL);
    }
    if append {
        flags |= os::O_APPEND;
    }
    if exclusive {
        flags |= os::O_CREAT | os::O_EXCL;
    } else {
        if create {
            flags |= os::O_CREAT;
        }
        if truncate {
            flags |= os::O_TRUNC;
        }
    }
    os::open(path, flags)
}
