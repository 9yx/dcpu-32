#![no_std]
#![no_main]

use core::{ffi::{c_char, CStr}, ptr};
use dcpu32_user::{
    ffi::*, signal::SIGPIPE, vm::{mmap, mprotect, munmap, MAP_ANONYMOUS, MAP_PRIVATE, PAGE_SIZE,
        PROT_NONE, PROT_READ, PROT_WRITE}, EACCES, EINVAL, ENOENT, ERANGE,
};

dcpu32_user::entry!(run);

fn copies_and_searches() {
    let mut buffer = [b'?'; 12];
    let dst = buffer.as_mut_ptr().cast::<c_char>();
    let text = c"ababa";
    let high = c"\xff";
    unsafe {
        assert_eq!(strcpy(dst, text.as_ptr()), dst);
        assert_eq!(&buffer[..7], b"ababa\0?");
        assert_eq!(strlen(dst), 5);
        assert_eq!(strchr(dst, i32::from(b'b')), dst.add(1));
        assert_eq!(strrchr(dst, i32::from(b'b')), dst.add(3));
        assert_eq!(strrchr(dst, 0), dst.add(5));
        assert!(strchr(dst, i32::from(b'z')).is_null());
        assert_eq!(strstr(dst, c"ba".as_ptr()), dst.add(1));
        assert_eq!(strstr(dst, c"".as_ptr()), dst);
        assert!(strstr(dst, c"babaa".as_ptr()).is_null());
        assert_eq!(strpbrk(dst, c"zb".as_ptr()), dst.add(1));
        assert_eq!(strspn(dst, c"ba".as_ptr()), 5);
        assert_eq!(strcspn(dst, c"b".as_ptr()), 1);
        assert!(strcmp(high.as_ptr(), c"z".as_ptr()) > 0);
        assert_eq!(strncmp(c"az".as_ptr(), c"ax".as_ptr(), 1), 0);
        assert_eq!(strcasecmp(c"Ab".as_ptr(), c"aB".as_ptr()), 0);
        assert_eq!(strncasecmp(c"Abz".as_ptr(), c"aBx".as_ptr(), 2), 0);
        assert!(strcoll(high.as_ptr(), c"z".as_ptr()) > 0);
        assert_eq!(strxfrm(ptr::null_mut(), text.as_ptr(), 0), 5);
        assert_eq!(strxfrm(dst, c"z".as_ptr(), buffer.len()), 1);
        assert_eq!(stpcpy(dst, c"x".as_ptr()), dst.add(1));
        assert_eq!(strcat(dst, c"ab".as_ptr()), dst);
        assert_eq!(strncat(dst, c"cdE".as_ptr(), 2), dst);
        assert_eq!(CStr::from_ptr(dst).to_bytes(), b"xabcd");
        assert_eq!(strlcpy(dst, c"xyz".as_ptr(), 2), 3);
        assert_eq!(strlcat(dst, c"12345".as_ptr(), 4), 6);
        assert_eq!(CStr::from_ptr(dst).to_bytes(), b"x12");
        assert_eq!(strlcat(ptr::null_mut(), c"a".as_ptr(), 0), 1);
        assert_eq!(stpncpy(dst, c"xy".as_ptr(), 4), dst.add(2));
        assert_eq!(&buffer[..4], b"xy\0\0");
        assert_eq!(stpncpy(dst, text.as_ptr(), 3), dst.add(3));
        assert_eq!(&buffer[..4], b"aba\0");
        assert_eq!(strncpy(dst, c"q".as_ptr(), 5), dst);
        assert_eq!(&buffer[..5], b"q\0\0\0\0");
        let copied = strdup(text.as_ptr());
        assert!(!copied.is_null() && copied != text.as_ptr().cast_mut());
        assert_eq!(CStr::from_ptr(copied), text);
        free(copied.cast());
        let copied = strndup(text.as_ptr(), 2);
        assert_eq!(CStr::from_ptr(copied), c"ab");
        free(copied.cast());
    }
    assert_eq!(ffs(0), 0);
    assert_eq!(ffs(i32::MIN), 32);
    assert_eq!(ffs(6), 2);
}

fn bytes_and_tokenization() {
    let data = b"\0a\xffb\0";
    let mut buffer = [b'!'; 8];
    let dst = buffer.as_mut_ptr();
    unsafe {
        assert_eq!(memchr(data.as_ptr().cast(), -1, data.len()), data.as_ptr().add(2).cast_mut().cast());
        assert_eq!(memmem(data.as_ptr().cast(), data.len(), b"b\0".as_ptr().cast(), 2),
                   data.as_ptr().add(3).cast_mut().cast());
        assert_eq!(memmem(data.as_ptr().cast(), data.len(), ptr::null(), 0), data.as_ptr().cast_mut().cast());
        assert_eq!(memccpy(dst.cast(), data.as_ptr().cast(), 255, data.len()), dst.add(3).cast());
    }
    assert_eq!(&buffer, b"\0a\xff!!!!!");

    let mut a = *b",,ab:cd,,\0";
    let mut b = *b"uno dos\0";
    let mut saved_a = ptr::null_mut();
    let mut saved_b = ptr::null_mut();
    unsafe {
        let first = strtok_r(a.as_mut_ptr().cast(), c",".as_ptr(), &mut saved_a);
        assert_eq!(CStr::from_ptr(first), c"ab:cd");
        let other = strtok_r(b.as_mut_ptr().cast(), c" ".as_ptr(), &mut saved_b);
        assert_eq!(CStr::from_ptr(other), c"uno");
        assert!(strtok_r(ptr::null_mut(), c",".as_ptr(), &mut saved_a).is_null());
        assert_eq!(CStr::from_ptr(strtok_r(ptr::null_mut(), c" ".as_ptr(), &mut saved_b)), c"dos");
        let mut words = *b"hi:there,friend\0";
        assert_eq!(CStr::from_ptr(strtok(words.as_mut_ptr().cast(), c":".as_ptr())), c"hi");
        assert_eq!(CStr::from_ptr(strtok(ptr::null_mut(), c",".as_ptr())), c"there");
        assert_eq!(CStr::from_ptr(strtok(ptr::null_mut(), c",".as_ptr())), c"friend");
        assert!(strtok(ptr::null_mut(), c",".as_ptr()).is_null());
    }
}

fn page_boundary() {
    let page = PAGE_SIZE as usize;
    unsafe {
        let map = mmap(ptr::null_mut(), page * 2, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0).unwrap();
        let past = map.add(page);
        let edge = past.sub(4);
        ptr::copy_nonoverlapping(b"WXYZ".as_ptr(), edge, 4);
        mprotect(past, page, PROT_NONE).unwrap();
        let string = edge.cast::<c_char>();
        let mut output = [0; 7];
        assert_eq!(strnlen(string, 4), 4);
        assert_eq!(strnlen(past.cast(), 0), 0);
        assert_eq!(strncmp(string, c"WXYZ-other".as_ptr(), 4), 0);
        assert_eq!(strncasecmp(string, c"wxyz-other".as_ptr(), 4), 0);
        assert_eq!(stpncpy(output.as_mut_ptr().cast(), string, 4), output.as_mut_ptr().cast::<c_char>().add(4));
        assert_eq!(&output[..4], b"WXYZ");
        assert!(memchr(edge.cast(), 0, 4).is_null());
        assert_eq!(strlcat(string, c"no".as_ptr(), 4), 6);
        edge.add(3).write(0);
        assert_eq!(strlen(string), 3);
        assert_eq!(strnlen(string, usize::MAX), 3);
        assert_eq!(strncpy(output.as_mut_ptr().cast(), string, 7), output.as_mut_ptr().cast());
        assert_eq!(&output, b"WXY\0\0\0\0");
        munmap(map, page * 2).unwrap();
    }
}

fn errors() {
    let mut message = [0u8; 64];
    unsafe {
        let errno = __dcpu_errno_location();
        errno.write(ENOENT as i32);
        assert_eq!(CStr::from_ptr(strerror(EACCES as i32)), c"Permission denied");
        assert_eq!(errno.read(), ENOENT as i32);
        assert_eq!(strerror_r(EACCES as i32, message.as_mut_ptr().cast(), message.len()), 0);
        assert_eq!(CStr::from_ptr(message.as_ptr().cast()), c"Permission denied");
        assert_eq!(strerror_r(EACCES as i32, message.as_mut_ptr().cast(), 4), ERANGE as i32);
        assert_eq!(&message[..4], b"Per\0");
        assert_eq!(strerror_r(4096, message.as_mut_ptr().cast(), message.len()), EINVAL as i32);
        assert_eq!(CStr::from_ptr(message.as_ptr().cast()), c"Unknown error");
        assert_eq!(errno.read(), ENOENT as i32);
        assert_eq!(CStr::from_ptr(strsignal(SIGPIPE)), c"Broken pipe");
        perror(c"strings".as_ptr());
        assert_eq!(errno.read(), ENOENT as i32);
    }
}

fn run() -> i32 {
    copies_and_searches();
    bytes_and_tokenization();
    page_boundary();
    errors();
    dcpu32_user::write(1, b"C strings ok\n").unwrap();
    0
}
