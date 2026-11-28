//! Integration probe. Runs in the POSIX service slot.
#![no_std]
#![no_main]

use dcpu32_user::{
    exchange_archive,
    ninep::{Client, Walk},
    receive, reply,
    server::Server,
    stat::{S_IFLNK, S_IFMT, S_IFREG},
    EACCES, O_RDONLY,
};

dcpu32_user::entry!(run);

static mut SERVICE: Server<'static> = Server::new();

fn put(byte: u8) {
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(byte)) };
}

fn read_archive() {
    let mut frame = [0; 512];
    let mut client = Client::new(&mut frame, exchange_archive);
    assert_eq!(client.negotiate(), Ok(512));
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

fn run() -> i32 {
    let service = unsafe { &mut *core::ptr::addr_of_mut!(SERVICE) };
    let Some((client, request)) = receive() else {
        return 1;
    };
    // Hold init's original call throughout the nested exchanges.
    read_archive();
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
