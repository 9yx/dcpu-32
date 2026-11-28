//! The regular ar containers used by rustc and llvm-ar. Rust metadata is not a link input.
pub(crate) fn members(mut bytes: &[u8]) -> Result<Vec<(String, &[u8])>, String> {
    bytes = bytes
        .strip_prefix(b"!<arch>\n")
        .ok_or("expected a regular ar archive")?;
    let mut result = Vec::new();
    let mut names: &[u8] = &[];
    while !bytes.is_empty() {
        let header = bytes.get(..60).ok_or("truncated archive header")?;
        if &header[58..] != b"`\n" {
            return Err("invalid archive header trailer".into());
        }
        let raw = std::str::from_utf8(&header[..16])
            .map_err(|_| "invalid archive name")?
            .trim_end();
        let size: usize = std::str::from_utf8(&header[48..58])
            .ok()
            .and_then(|n| n.trim().parse().ok())
            .ok_or("invalid archive member size")?;
        let (mut data, rest) = bytes[60..]
            .split_at_checked(size)
            .ok_or("truncated archive member")?;
        bytes = rest.get(size % 2..).ok_or("missing archive padding")?;
        let name = match raw {
            "/" | "/SYM64/" => continue,
            "//" => {
                names = data;
                continue;
            }
            _ if raw.starts_with("#1/") => {
                let length = raw[3..]
                    .parse::<usize>()
                    .map_err(|_| "invalid BSD archive name length")?;
                let (name, body) = data
                    .split_at_checked(length)
                    .ok_or("truncated BSD archive name")?;
                data = body;
                std::str::from_utf8(name)
                    .map_err(|_| "invalid archive filename")?
                    .trim_end_matches('\0')
            }
            _ if raw.starts_with('/') => {
                let pos: usize = raw[1..].parse().map_err(|_| "invalid long-name offset")?;
                let tail = names
                    .get(pos..)
                    .ok_or("archive name outside string table")?;
                let end = tail
                    .iter()
                    .position(|b| *b == b'\n')
                    .ok_or("unterminated archive name")?;
                std::str::from_utf8(&tail[..end])
                    .map_err(|_| "invalid archive filename")?
                    .trim_end_matches('/')
            }
            name => name.trim_end_matches('/'),
        };
        if !matches!(name, "lib.rmeta" | "lib.rmeta-link") && !name.starts_with("__.SYMDEF") {
            result.push((name.to_owned(), data));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::members;

    #[test]
    fn rust_metadata_and_index_are_skipped_but_long_cgu_names_survive() {
        let mut archive = b"!<arch>\n".to_vec();
        let long_name = "compiler_builtins.hash-cgu.125.rcgu.o";
        let names = format!("{long_name}/\n");
        for (name, bytes) in [
            ("/", b"index".as_slice()),
            ("//", names.as_bytes()),
            ("lib.rmeta/", b"rust metadata"),
            ("lib.rmeta-link/", b"link metadata"),
            ("/0", b"native object"),
        ] {
            let header = format!(
                "{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                0,
                0,
                0,
                644,
                bytes.len()
            );
            archive.extend_from_slice(header.as_bytes());
            archive.extend_from_slice(bytes);
            if bytes.len() % 2 != 0 {
                archive.push(b'\n');
            }
        }
        assert_eq!(
            members(&archive).unwrap(),
            [(long_name.to_string(), b"native object".as_slice())]
        );
    }
}
