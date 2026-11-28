//! Integration probe. Runs in the POSIX service slot.
#![no_std]
#![no_main]

use dcpu32_user::{
    exchange_archive,
    ninep::{Client, Fid, Walk},
    receive, reply,
    server::Server,
    stat::{S_IFLNK, S_IFMT, S_IFREG},
    AT_REMOVEDIR, EACCES, EBADF, EEXIST, ENOENT, ENOTDIR, ENOTEMPTY, EPERM,
    O_APPEND, O_CREAT, O_DIRECTORY, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY,
};

dcpu32_user::entry!(run);

const EINVAL: u32 = 22;

static mut SERVICE: Server<'static> = Server::new();

fn put(byte: u8) {
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

type Exchange = fn(&mut [u8], usize) -> Result<usize, u32>;
type Connection<'a> = Client<'a, Exchange>;

fn read_archive(client: &mut Connection<'_>) {
    assert_eq!(client.attach(17, b"root", b""), Err(EACCES));
    let (root, _) = client.attach(0, b"root", b"").unwrap();
    assert_eq!(
        client.walk(root, &[b"data", b"child"]),
        Ok(Walk::Partial { count: 1 })
    );

    let Walk::Complete {
        fid: link,
        qid: Some(qid),
    } = client.walk(root, &[b"alias"]).unwrap()
    else {
        panic!("link walk")
    };
    let (link_qid, link_stat) = client.getattr(link, 1).unwrap();
    assert_eq!(link_qid, qid);
    assert_eq!(link_stat.st_mode & S_IFMT, S_IFLNK);
    let mut name = [0; 32];
    let length = client.read_link(link, &mut name).unwrap();
    assert_eq!(&name[..length], b"data");
    client.clunk(link).unwrap();

    let Walk::Complete {
        fid,
        qid: Some(qid),
    } = client.walk(root, &[&name[..length]]).unwrap()
    else {
        panic!("file walk")
    };
    let (file_qid, info) = client.getattr(fid, 1).unwrap();
    assert_eq!(file_qid, qid);
    assert_eq!(info.st_mode & S_IFMT, S_IFREG);
    let file = client.open(fid, O_RDONLY).unwrap();
    assert_eq!(file.qid, qid);
    let mut data = [0; 64];
    let first = client.read(file, 0, &mut data[..7]).unwrap();
    let rest = client.read(file, first as u64, &mut data[first..]).unwrap();
    assert_eq!((first + rest) as i64, info.st_size);
    assert_eq!(
        client.read(file, info.st_size as u64, &mut data[..1]),
        Ok(0)
    );
    client.clunk(fid).unwrap();
    client.clunk(root).unwrap();
    for &byte in &data[..first + rest] {
        put(byte);
    }
}

fn walked(client: &mut Connection<'_>, root: Fid, names: &[&[u8]]) -> Fid {
    let Walk::Complete { fid, .. } = client.walk(root, names).unwrap() else {
        panic!("partial walk")
    };
    fid
}

fn write_tmp(client: &mut Connection<'_>, root: Fid) {
    assert_eq!(client.attach(0, b"root", b""), Err(EACCES));
    assert_eq!(client.mkdir(root, b"..", 0o777, 100), Err(EINVAL));
    assert_eq!(client.mkdir(root, b"data", 0o770, 300), Err(EPERM));
    let directory = client.mkdir(root, b"data", 0o770, 200).unwrap();
    let parent = walked(client, root, &[b"data"]);
    let (qid, info) = client.getattr(parent, 4).unwrap();
    assert_eq!(qid, directory);
    assert_eq!((info.st_uid, info.st_gid, info.st_mode & 0o777), (1000, 200, 0o770));
    let entry = walked(client, parent, &[]);
    let file = client.create(entry, b"record", O_RDWR | O_CREAT | O_EXCL, 0o640, 200).unwrap();
    let other = walked(client, parent, &[]);
    assert_eq!(client.create(other, b"record", O_RDWR | O_EXCL, 0o640, 200), Err(EEXIST));
    assert_eq!(client.getattr(other, 4).unwrap().0, directory);
    assert_ne!(file.qid, directory);
    assert_eq!((client.getattr(entry, 4).unwrap().1.st_mode & S_IFMT), S_IFREG);

    let data = [b'x'; 600];
    let first = client.write(file, 3, &data).unwrap();
    assert_eq!(first, 512 - 23);
    assert_eq!(client.write(file, 3 + first as u64, &data[first..]), Ok(600 - first));
    let mut bytes = [0; 32];
    assert_eq!(client.read(file, 0, &mut bytes), Ok(32));
    assert_eq!(&bytes[..3], &[0; 3]);
    assert_eq!(&bytes[3..], &[b'x'; 29]);

    let reader = walked(client, parent, &[b"record"]);
    let reader = client.open(reader, O_RDONLY).unwrap();
    assert_eq!(client.write(reader, 0, b"no"), Err(EBADF));
    let appender = walked(client, parent, &[b"record"]);
    let appender = client.open(appender, O_WRONLY | O_APPEND).unwrap();
    assert_eq!(client.read(appender, 0, &mut bytes), Err(EBADF));
    assert_eq!(client.write(appender, 0, b"!"), Ok(1));
    assert_eq!(client.read(reader, 602, &mut bytes), Ok(2));
    assert_eq!(&bytes[..2], b"x!");
    client.clunk(reader.fid).unwrap();
    client.clunk(appender.fid).unwrap();

    let listing = walked(client, parent, &[]);
    let listing = client.open(listing, O_RDONLY | O_DIRECTORY).unwrap();
    let mut page = client.read_directory(listing, 0, 51).unwrap();
    assert_eq!(page.next_entry().unwrap().unwrap().name, b".");
    let dotdot = page.next_entry().unwrap().unwrap();
    assert_eq!(dotdot.name, b"..");
    assert!(page.next_entry().unwrap().is_none());
    let cookie = dotdot.next;
    let mut page = client.read_directory(listing, cookie, 64).unwrap();
    let member = page.next_entry().unwrap().unwrap();
    assert_eq!((member.name, member.qid), (b"record".as_slice(), file.qid));
    assert!(page.next_entry().unwrap().is_none());
    client.clunk(listing.fid).unwrap();

    assert_eq!(client.unlink(parent, b"record", AT_REMOVEDIR), Err(ENOTDIR));
    assert_eq!(client.unlink(root, b"data", AT_REMOVEDIR), Err(ENOTEMPTY));
    assert_eq!(client.unlink(parent, b"record", 0), Ok(()));
    assert_eq!(client.walk(parent, &[b"record"]), Err(ENOENT));
    assert_eq!(client.getattr(file.fid, 4).unwrap().1.st_nlink, 0);
    let fresh = client.create(other, b"record", O_RDWR | O_EXCL, 0o400, 200).unwrap();
    assert_ne!(fresh.qid, file.qid);
    assert_eq!(client.write(fresh, 0, b"new"), Ok(3));
    assert_eq!(client.read(file, 602, &mut bytes), Ok(2));
    assert_eq!(&bytes[..2], b"x!");
    client.clunk(file.fid).unwrap();
    assert_eq!(client.read(file, 0, &mut bytes), Err(EBADF));
    let denied = walked(client, parent, &[b"record"]);
    assert_eq!(client.open(denied, O_WRONLY | O_TRUNC), Err(EACCES));
    assert_eq!(client.getattr(denied, 4).unwrap().1.st_size, 3);
    client.clunk(denied).unwrap();
    client.clunk(fresh.fid).unwrap();
    client.unlink(parent, b"record", 0).unwrap();
    client.unlink(root, b"data", AT_REMOVEDIR).unwrap();
    client.clunk(parent).unwrap();
    client.clunk(root).unwrap();
    for &byte in b"9P tmpfs writes and fid lifetimes OK\n" {
        put(byte);
    }
}

fn run() -> i32 {
    let service = unsafe { &mut *core::ptr::addr_of_mut!(SERVICE) };
    let Some((client, request)) = receive() else {
        return 1;
    };
    // Hold init's original call throughout the nested exchanges.
    let mut frame = [0; 512];
    let mut connection = Client::new(&mut frame, exchange_archive as Exchange);
    assert_eq!(connection.negotiate(), Ok(512));
    match connection.attach(1000, b"guest", b"") {
        Ok((root, _)) => write_tmp(&mut connection, root),
        Err(EACCES) => read_archive(&mut connection),
        Err(_) => panic!("attach"),
    }
    let words = service.request(client, request, put, |_| Ok(None)).unwrap();
    assert!(reply(client, words));
    while let Some((client, request)) = receive() {
        let words = service.request(client, request, put, |_| Ok(None)).unwrap();
        assert!(reply(client, words));
    }
    for &byte in b"archive IPC stopped\n" {
        put(byte);
    }
    0
}
