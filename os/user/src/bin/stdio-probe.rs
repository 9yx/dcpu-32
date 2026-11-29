#![no_std]
#![no_main]

use core::{ffi::c_char, ptr};
use dcpu32_user::{
    close, dup, fstat, lseek, open, pipe, pipe2, read, write, EAGAIN, EILSEQ, EOVERFLOW, ESPIPE, O_NONBLOCK, O_RDWR, O_WRONLY,
    SEEK_CUR, SEEK_END, SEEK_SET,
    ffi::{
        __dcpu_errno_location, clearerr, fclose, fdopen, feof, ferror, fflush, fgetc, fgetpos, fgets,
        fileno, fopen, fputc, fread, freopen, fseek, fseeko, fsetpos, ftell, ftello, fwrite, rewind,
        dprintf, fprintf, setvbuf, snprintf, ungetc,
    },
};

dcpu32_user::entry!(run);

const FULL: i32 = 0;
const LINE: i32 = 1;
const NONE: i32 = 2;

fn run() -> i32 {
    unsafe {
        buffered_file();
        append_and_reopen();
        pipe_streams();
        formatted();
    }
    let message = b"stdio ok\n";
    i32::from(write(1, message) != Ok(message.len()))
}

unsafe fn formatted() {
    let mut bytes = [0u8; 64];
    let address = bytes.as_mut_ptr().cast();
    let mut count = -1i16;
    let length = snprintf(
        address, bytes.len(), c"%3$*2$.*1$f:%4$lld:%5$.2s%6$hn".as_ptr(),
        2i32, 6i32, 2.5f64, -4_294_967_297i64, b"abc".as_ptr(), &mut count as *mut i16,
    );
    let expected = b"  2.50:-4294967297:ab";
    assert_eq!(length, expected.len() as i32);
    assert_eq!(i32::from(count), length);
    assert_eq!(&bytes[..length as usize], expected);
    assert_eq!(bytes[length as usize], 0);
    assert_eq!(snprintf(address, 4, c"%+07.1f".as_ptr(), -0.0f64), 7);
    assert_eq!(&bytes[..4], b"-00\0");
    assert_eq!(snprintf(ptr::null_mut(), 0, c"%*d".as_ptr(), i32::MAX, 1i32), i32::MAX);
    assert_eq!(snprintf(ptr::null_mut(), 0, c"%*d!".as_ptr(), i32::MAX, 1i32), -1);
    assert_eq!(__dcpu_errno_location().read(), EOVERFLOW as i32);
    assert_eq!(snprintf(address, bytes.len(), c"%.2ls".as_ptr(), [65i32, 66].as_ptr()), 2);
    assert_eq!(&bytes[..3], b"AB\0");
    assert_eq!(snprintf(address, bytes.len(), c"%C:%.2S".as_ptr(), 67i32, [65i32, 66].as_ptr()), 4);
    assert_eq!(&bytes[..5], b"C:AB\0");
    assert_eq!(snprintf(address, bytes.len(), c"%lc".as_ptr(), 0x100i32), -1);
    assert_eq!(__dcpu_errno_location().read(), EILSEQ as i32);

    let stream = fopen(c"/tmp/formatted".as_ptr(), c"w+".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(fprintf(stream, c"%#x %.0e".as_ptr(), 16u32, 25.0f64), 10);
    assert_eq!(fstat(fileno(stream)).unwrap().st_size, 0);
    assert_eq!(fflush(stream), 0);
    assert_eq!(fstat(fileno(stream)).unwrap().st_size, 10);
    let (reader, writer) = pipe().unwrap();
    assert_eq!(dprintf(writer, c"%d %% %c".as_ptr(), 42i32, 65i32), 6);
    close(writer).unwrap();
    assert_eq!(read(reader, &mut bytes), Ok(6));
    assert_eq!(&bytes[..6], b"42 % A");
    close(reader).unwrap();
    assert_eq!(fclose(stream), 0);
}

unsafe fn buffered_file() {
    let mut storage = [0u8; 16];
    let stream = fopen(c"/tmp/stdio".as_ptr(), c"w+b".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(setvbuf(stream, storage.as_mut_ptr().cast(), FULL, storage.len()), 0);
    let fd = fileno(stream);
    assert!(fd >= 3);

    assert_eq!(fwrite(b"abc\nxyz".as_ptr().cast(), 1, 7, stream), 7);
    assert_eq!(ftell(stream), 7);
    assert_eq!(fstat(fd).unwrap().st_size, 0);
    assert_eq!(fflush(ptr::null_mut()), 0);
    assert_eq!(fstat(fd).unwrap().st_size, 7);

    rewind(stream);
    assert_eq!(fgetc(stream), i32::from(b'a'));
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(7));
    assert_eq!(ungetc(i32::from(b'X'), stream), i32::from(b'X'));
    let mut position = -1;
    assert_eq!(fgetpos(stream, &mut position), 0);
    assert_eq!(position, 0);
    assert_eq!(fseeko(stream, 1, SEEK_CUR as i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'b'));
    assert_eq!(fflush(stream), 0);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(2));

    assert_eq!(fsetpos(stream, &position), 0);
    let mut text = [0 as c_char; 8];
    assert_eq!(fgets(text.as_mut_ptr(), text.len() as i32, stream), text.as_mut_ptr());
    assert_eq!(&text[..5], &[97, 98, 99, 10, 0]);
    let mut rest = [0u8; 4];
    assert_eq!(fread(rest.as_mut_ptr().cast(), 2, 2, stream), 1);
    assert_eq!(&rest[..3], b"xyz");
    assert_ne!(feof(stream), 0);
    assert_eq!(ferror(stream), 0);
    assert_eq!(fseek(stream, -1, SEEK_END as i32), 0);
    assert_eq!(feof(stream), 0);
    assert_eq!(fgetc(stream), i32::from(b'z'));
    let alias = dup(fd).unwrap();
    assert_eq!(fseek(stream, 0, SEEK_SET as i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'a'));
    assert_eq!(fclose(stream), 0);
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(1));
    close(alias).unwrap();
}

unsafe fn append_and_reopen() {
    let fd = open(b"/tmp/stdio", O_RDWR).unwrap();
    let stream = fdopen(fd, c"a".as_ptr());
    assert!(!stream.is_null());
    assert_eq!(ftello(stream), 0);
    assert_eq!(fputc(i32::from(b'!'), stream), i32::from(b'!'));
    assert_eq!(ftello(stream), 8);
    assert_eq!(fstat(fd).unwrap().st_size, 7);
    assert_eq!(freopen(c"/tmp/stdio".as_ptr(), c"r".as_ptr(), stream), stream);
    assert_eq!(fstat(fileno(stream)).unwrap().st_size, 8);
    assert_eq!(fputc(1, stream), -1);
    assert_ne!(ferror(stream), 0);
    clearerr(stream);
    assert_eq!(ferror(stream), 0);
    assert_eq!(fseek(stream, -1, SEEK_END as i32), 0);
    assert_eq!(fgetc(stream), i32::from(b'!'));
    assert_eq!(fclose(stream), 0);

    let fd = open(b"/tmp/stdio", O_WRONLY).unwrap();
    assert!(fdopen(fd, c"r".as_ptr()).is_null());
    assert!(fstat(fd).is_ok());
    close(fd).unwrap();
}

unsafe fn pipe_streams() {
    let (reader, writer) = pipe2(O_NONBLOCK).unwrap();
    let output = fdopen(writer, c"w".as_ptr());
    assert!(!output.is_null());
    assert_eq!(setvbuf(output, ptr::null_mut(), LINE, 8), 0);
    assert_eq!(fwrite(b"line\nT".as_ptr().cast(), 1, 6, output), 6);
    let mut data = [0; 8];
    assert_eq!(read(reader, &mut data), Ok(5));
    assert_eq!(&data[..5], b"line\n");
    assert_eq!(read(reader, &mut data), Err(EAGAIN));

    let (wake, sender) = pipe().unwrap();
    let input = fdopen(wake, c"r".as_ptr());
    assert!(!input.is_null());
    assert_eq!(setvbuf(input, ptr::null_mut(), NONE, 0), 0);
    assert_eq!(write(sender, b"x"), Ok(1));
    close(sender).unwrap();
    assert_eq!(fgetc(input), i32::from(b'x'));
    assert_eq!(read(reader, &mut data), Ok(1));
    assert_eq!(data[0], b'T');
    assert_eq!(fseek(input, 0, SEEK_CUR as i32), -1);
    assert_eq!(__dcpu_errno_location().read(), ESPIPE as i32);
    assert_eq!(fgetc(input), -1);
    assert_ne!(feof(input), 0);
    assert_eq!(ferror(input), 0);
    assert_eq!(fclose(input), 0);
    assert_eq!(fclose(output), 0);
    assert_eq!(read(reader, &mut data), Ok(0));
    close(reader).unwrap();
}
