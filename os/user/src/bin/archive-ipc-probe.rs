//! Integration probe. Runs in the POSIX service slot.
#![no_std]
#![no_main]

use dcpu32_os_abi::{ARCHIVE_FRAME_MAX, IO_BUFFER_MAX};
use dcpu32_user::{
    archive::NoDisk, copy_from_caller, decode_io_defer, exchange_archive,
    ninep::{ArchiveFrame, Client, Fid, SetAttributes, Walk},
    receive, reply,
    server::Server,
    stat::{TimeUpdate, Timespec, S_IFLNK, S_IFMT, S_IFREG},
    AT_REMOVEDIR, EACCES, EBADF, EEXIST, EFBIG, ELOOP, ENOENT, ENOSYS, ENOTDIR, ENOTEMPTY, EPERM,
    O_APPEND, O_CREAT, O_DIRECTORY, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY,
};

dcpu32_user::entry!(run);

const EINVAL: u32 = 22;
// 9P2000.L wire bits for synchronized opens.
const WIRE_DSYNC: u32 = 0o00010000;
const WIRE_SYNC: u32 = 0o04000000;

static mut SCRATCH: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut SERVICE: Server<'static> = Server::with_process_ops(
    NoDisk,
    |_, _| Err(ENOSYS),
    |_, _, _| Err(ENOSYS),
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
).with_input_copy(copy_from_caller);
static mut LARGE_FRAME: ArchiveFrame = ArchiveFrame::ZERO;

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

fn read_full_page() {
    let frame = unsafe { &mut (*core::ptr::addr_of_mut!(LARGE_FRAME)).0.bytes };
    let mut client = Client::new(frame, exchange_archive as Exchange);
    assert_eq!(client.negotiate(), Ok(ARCHIVE_FRAME_MAX));
    let (root, _) = client.attach(0, b"root", b"").unwrap();
    let fid = walked(&mut client, root, &[b"block"]);
    let file = client.open(fid, O_RDONLY).unwrap();
    let mut data = [0; IO_BUFFER_MAX];
    assert_eq!(client.read(file, 0, &mut data), Ok(IO_BUFFER_MAX));
    assert!(data.iter().enumerate().all(|(index, &byte)| byte == index as u8));
    assert_eq!(client.read(file, IO_BUFFER_MAX as u64, &mut data), Ok(0));
    client.clunk(fid).unwrap();
    client.clunk(root).unwrap();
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
    let file = client.create(entry, b"record", O_RDWR | O_CREAT | O_EXCL | WIRE_DSYNC, 0o640, 200).unwrap();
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
    let appender = client.open(appender, O_WRONLY | O_APPEND | WIRE_SYNC).unwrap();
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
    tmp_metadata(client, root);
    check_queue_namespace(client, root);
    client.clunk(root).unwrap();
    for &byte in b"9P tmpfs writes and fid lifetimes OK\n" {
        put(byte);
    }
}

fn check_queue_namespace(client: &mut Connection<'_>, tmp: Fid) {
    let (root, qid) = client.attach(1000, b"writer", b"mqueue").unwrap();
    assert_ne!(client.getattr(tmp, 4).unwrap().0.path, qid.path);
    assert_eq!(client.getattr(root, 4).unwrap().1.st_mode & 0o7777, 0o1777);

    let name = b"jobs";
    let old = walked(client, root, &[]);
    let old = client.create(old, name, O_RDWR | O_EXCL, 0o640, 200).unwrap();
    assert_eq!(client.walk(tmp, &[name]), Err(ENOENT));
    assert_eq!(client.write(old, 0, b"old"), Ok(3));
    client.unlink(root, name, 0).unwrap();
    assert_eq!(client.walk(root, &[name]), Err(ENOENT));
    let new = walked(client, root, &[]);
    let new = client.create(new, name, O_RDWR | O_EXCL, 0o640, 200).unwrap();
    assert_ne!(new.qid.path, old.qid.path);
    let mut buffer = [0; 3];
    assert_eq!(client.read(new, 0, &mut buffer), Ok(0));
    assert_eq!(client.read(old, 0, &mut buffer), Ok(3));
    assert_eq!(&buffer, b"old");
    client.clunk(old.fid).unwrap();
    client.clunk(new.fid).unwrap();
    client.unlink(root, name, 0).unwrap();
    client.clunk(root).unwrap();
}

fn tmp_metadata(client: &mut Connection<'_>, root: Fid) {
    // This session's user may write the 0777 export root owned by UID 0.
    let attrs = SetAttributes { times: [TimeUpdate::Now; 2], ..SetAttributes::default() };
    client.setattr(root, attrs).unwrap();
    let explicit = TimeUpdate::Explicit(Timespec::new(1, 0));
    let attrs = SetAttributes { times: [explicit, TimeUpdate::Omit], ..SetAttributes::default() };
    assert_eq!(client.setattr(root, attrs), Err(EPERM));
    client.mkdir(root, b"a", 0o700, 100).unwrap();
    let b = client.mkdir(root, b"b", 0o700, 100).unwrap();
    let left = walked(client, root, &[b"a"]);
    let right = walked(client, root, &[b"b"]);
    let child = client.mkdir(left, b"child", 0o700, 100).unwrap();
    let held = walked(client, left, &[b"child"]);
    client.rename_at(left, b"child", right, b"moved").unwrap();
    assert_eq!(client.walk(left, &[b"child"]), Err(ENOENT));
    assert_eq!(client.getattr(held, 4).unwrap().0, child);
    let up = walked(client, held, &[b".."]);
    assert_eq!(client.getattr(up, 4).unwrap().0, b);
    client.clunk(up).unwrap();
    assert_eq!(client.rename_at(root, b"b", held, b"cycle"), Err(EINVAL));

    let file = walked(client, held, &[]);
    let file = client.create(file, b"content", O_RDWR | O_EXCL, 0o660, 200).unwrap();
    assert_eq!(client.write(file, 0, b"abcdef"), Ok(6));
    assert_eq!(client.link(left, held, b"directory-link"), Err(EPERM));
    client.link(left, file.fid, b"cache").unwrap();
    assert_eq!(client.link(left, file.fid, b"cache"), Err(EEXIST));
    let alias = walked(client, left, &[b"cache"]);
    let (qid, info) = client.getattr(alias, 4).unwrap();
    assert_eq!(qid, file.qid);
    assert_eq!(info.st_nlink, 2);
    let alias = client.open(alias, O_RDONLY).unwrap();

    let link = client.symlink(held, b"alias", b"../moved/content", 100).unwrap();
    let link_fid = walked(client, held, &[b"alias"]);
    let (qid, info) = client.getattr(link_fid, 4).unwrap();
    assert_eq!(qid, link);
    assert_eq!(info.st_mode & S_IFMT, S_IFLNK);
    let mut bytes = [0; 20];
    assert_eq!(client.open(link_fid, O_RDONLY), Err(ELOOP));
    let count = client.read_link(link_fid, &mut bytes).unwrap();
    assert_eq!(&bytes[..count], b"../moved/content");
    client.clunk(link_fid).unwrap();

    let victim = walked(client, right, &[]);
    let victim = client.create(victim, b"victim", O_RDWR | O_EXCL, 0o600, 100).unwrap();
    assert_eq!(client.write(victim, 0, b"prior"), Ok(5));
    client.rename_at(held, b"content", right, b"victim").unwrap();
    let current = walked(client, right, &[b"victim"]);
    assert_eq!(client.getattr(current, 4).unwrap().0, file.qid);
    assert_eq!(client.getattr(victim.fid, 4).unwrap().1.st_nlink, 0);
    assert_eq!(client.read(victim, 0, &mut bytes), Ok(5));
    assert_eq!(&bytes[..5], b"prior");

    let attrs = SetAttributes { mode: Some(0o600), size: Some(u64::MAX), ..SetAttributes::default() };
    assert_eq!(client.setattr(file.fid, attrs), Err(EFBIG));
    assert_eq!(client.getattr(current, 4).unwrap().1.st_mode & 0o777, 0o660);
    let attrs = SetAttributes { mode: Some(0o700), uid: Some(0), ..SetAttributes::default() };
    assert_eq!(client.setattr(file.fid, attrs), Err(EPERM));
    let attrs = SetAttributes { size: Some(3), ..SetAttributes::default() };
    assert_eq!(client.setattr(alias.fid, attrs), Err(EBADF));
    let attrs = SetAttributes { mode: Some(0), gid: Some(100), ..attrs };
    client.setattr(file.fid, attrs).unwrap();
    let (_, info) = client.getattr(current, 4).unwrap();
    assert_eq!((info.st_mode & 0o777, info.st_uid, info.st_gid, info.st_size), (0, 1000, 100, 3));
    let attrs = SetAttributes { size: Some(5), ..SetAttributes::default() };
    assert_eq!(client.setattr(current, attrs), Err(EACCES));
    client.setattr(file.fid, attrs).unwrap();
    assert_eq!(client.read(alias, 0, &mut bytes), Ok(5));
    assert_eq!(&bytes[..5], b"abc\0\0");
    let attrs = SetAttributes { size: Some(0), ..SetAttributes::default() };
    client.setattr(file.fid, attrs).unwrap();
    assert_eq!(client.getattr(current, 4).unwrap().1.st_size, 0);
    assert_eq!(client.read(alias, 0, &mut bytes), Ok(0));

    let atime = Timespec::new(-7, 123_456_789);
    let times = [TimeUpdate::Explicit(atime), TimeUpdate::Now];
    client.setattr(file.fid, SetAttributes { times, ..SetAttributes::default() }).unwrap();
    let (_, updated) = client.getattr(current, 4).unwrap();
    assert_eq!(updated.st_atim, atime);
    assert_eq!(updated.st_mtim, updated.st_ctim);
    let invalid = TimeUpdate::Explicit(Timespec::new(1, -1));
    let attrs = SetAttributes { mode: Some(0o600), times: [invalid, TimeUpdate::Omit], ..SetAttributes::default() };
    assert_eq!(client.setattr(file.fid, attrs), Err(EINVAL));
    let attrs = SetAttributes { size: Some(u64::MAX), times, ctime: true, ..SetAttributes::default() };
    assert_eq!(client.setattr(file.fid, attrs), Err(EFBIG));
    assert_eq!(client.getattr(current, 4).unwrap().1, updated);

    for fid in [current, victim.fid, alias.fid, file.fid, held, left, right] {
        client.clunk(fid).unwrap();
    }
    for &byte in b"9P tmpfs metadata, links and rename anchors OK\n" {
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
        Err(EACCES) => {
            read_archive(&mut connection);
            read_full_page();
        }
        Err(_) => panic!("attach"),
    }
    let mut serve = |client, mut request| {
        decode_io_defer(&mut request);
        let words = service.request(client, request, put, |_| Ok(None)).unwrap();
        assert!(reply(client, words));
    };
    serve(client, request);
    while let Some((client, request)) = receive() {
        serve(client, request);
    }
    for &byte in b"archive IPC stopped\n" {
        put(byte);
    }
    0
}
