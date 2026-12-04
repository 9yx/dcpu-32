//! Translate an accounting line into its published device pathname.

pub fn terminal_name(path: &[u8]) -> &[u8] {
    path.strip_prefix(b"/dev/").unwrap_or(path)
}

pub fn device_path<'a>(line: &[u8], output: &'a mut [u8]) -> Option<&'a [u8]> {
    let line = if line == b"tty" { b"console".as_slice() } else { line };
    if line.split(|&byte| byte == b'/').any(|part| matches!(part, b"" | b"." | b".."))
        || line.contains(&0)
    {
        return None;
    }
    let path = output.get_mut(..5 + line.len())?;
    path[..5].copy_from_slice(b"/dev/");
    path[5..].copy_from_slice(line);
    Some(path)
}
