; Independent ILP32 caller linked only to the C archive and DCPU runtime.
.text
.globl _start
.type _start,@function
_start:
    ADDI SP, SP, -1008
    CALL __dcpu_errno_location
    BEQ A, ZERO, fail
    BNE A, TP, fail
    LDW A, [A]
    BNE A, ZERO, fail
    ; Two thread blocks in the same address space own independent errno cells.
    SET I, TP
    ADDI TP, SP, 928
    CALL __dcpu_errno_location
    BNE A, TP, fail
    LI B, 17
    STW B, [A]
    ADDI TP, SP, 944
    CALL __dcpu_errno_location
    BNE A, TP, fail
    LI B, 14
    STW B, [A]
    LDW A, [SP+928]
    LI B, 17
    BNE A, B, fail
    SET TP, ZERO
    CALL __dcpu_errno_location
    BEQ A, ZERO, fail
    BEQ A, I, fail
    LDW A, [A]
    BNE A, ZERO, fail
    SET TP, I
    CALL check_uname
    LA A, fifo_path
    LI B, 0x1180 ; S_IFIFO | 0600
    SET C, ZERO
    CALL mknod
    BNE A, ZERO, fail
    LI A, -1 ; absolute path ignores dirfd
    LA B, fifo_path
    LI C, 0x1180
    SET X, ZERO
    CALL mknodat
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 17 ; EEXIST
    BNE A, B, fail
    LA A, fifo_path
    CALL unlink
    BNE A, ZERO, fail
    SET A, ZERO
    LI B, 8
    LA C, memory_mode
    CALL fmemopen
    BEQ A, ZERO, fail
    STW A, [SP+64]
    SET B, A
    LI A, 90
    CALL fputc
    LI B, 90
    BNE A, B, fail
    LDW A, [SP+64]
    SET B, ZERO
    SET C, ZERO ; SEEK_SET
    CALL fseek
    BNE A, ZERO, fail
    LDW A, [SP+64]
    CALL fgetc
    LI B, 90
    BNE A, B, fail
    LDW A, [SP+64]
    CALL fclose
    BNE A, ZERO, fail
    LI A, 1 ; CLOCK_MONOTONIC
    SET B, ZERO
    CALL clock_getres
    BNE A, ZERO, fail
    LI A, 1
    ADDI B, SP, 80
    CALL clock_getres
    BNE A, ZERO, fail
    LDW A, [SP+80]
    BNE A, ZERO, fail
    LDW A, [SP+84]
    BNE A, ZERO, fail
    LDW A, [SP+88]
    LI B, 1000
    BNE A, B, fail
    LI A, 1
    ADDI B, SP, 80
    CALL clock_gettime
    BNE A, ZERO, fail
    STW ZERO, [SP+80]
    STW ZERO, [SP+84]
    STW ZERO, [SP+88]
    ADDI A, SP, 80
    SET B, ZERO
    CALL nanosleep
    BNE A, ZERO, fail
    LI A, 1
    LI B, 1 ; TIMER_ABSTIME
    ADDI C, SP, 80
    SET X, ZERO
    CALL clock_nanosleep
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LI B, 6
    STW B, [A]
    LI A, 1
    LI B, 2 ; invalid flags
    ADDI C, SP, 80
    SET X, ZERO
    CALL clock_nanosleep
    LI B, 22 ; EINVAL
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 6
    BNE A, B, fail
    LI A, 0 ; CLOCK_REALTIME
    ADDI B, SP, 80
    CALL clock_gettime
    BNE A, ZERO, fail
    LDW A, [SP+80]
    BNE A, ZERO, fail
    LI A, 234
    STW A, [SP+80]
    STW ZERO, [SP+84]
    LI A, 999
    STW A, [SP+88]
    SET A, ZERO
    ADDI B, SP, 80
    CALL clock_settime
    BNE A, ZERO, fail
    SET A, ZERO
    ADDI B, SP, 80
    CALL clock_gettime
    BNE A, ZERO, fail
    LDW A, [SP+80]
    LI B, 234
    BNE A, B, fail
    LDW A, [SP+84]
    BNE A, ZERO, fail
    LDW A, [SP+88]
    BNE A, ZERO, fail
    CALL getpid
    LI B, 1
    BNE A, B, fail
    CALL getppid
    BNE A, ZERO, fail
    CALL getpgrp
    LI B, 1
    BNE A, B, fail
    SET A, ZERO
    CALL getsid
    LI B, 1
    BNE A, B, fail
    SET A, ZERO
    SET B, ZERO
    CALL setpgid
    LI B, -1
    BNE A, B, fail
    CALL setsid
    LI B, -1
    BNE A, B, fail
    LI A, 5
    CALL alarm
    BNE A, ZERO, fail
    SET A, ZERO
    CALL alarm
    LI B, 5
    BNE A, B, fail
    LI A, 1 ; stdout
    STW A, [SP+32]
    LI A, 0xCAFE0004 ; revents sentinel and POLLOUT request
    STW A, [SP+36]
    ADDI A, SP, 32
    LI B, 1
    SET C, ZERO
    CALL poll
    LI B, 1
    BNE A, B, fail
    LDW A, [SP+36]
    LI B, 0x00040004
    BNE A, B, fail
    STW ZERO, [SP+40] ; timespec seconds, nanoseconds and padding
    STW ZERO, [SP+44]
    STW ZERO, [SP+48]
    STW ZERO, [SP+52]
    LI A, 512
    STW A, [SP+56] ; temporary blocked SIGUSR1
    ADDI A, SP, 32
    LI B, 1
    ADDI C, SP, 40
    ADDI X, SP, 56
    CALL ppoll
    LI B, 1
    BNE A, B, fail
    LDW A, [SP+36]
    LI B, 0x00040004
    BNE A, B, fail
    LI A, 2
    STW A, [SP+32] ; stdout bit
    SET B, ZERO
    ADDI C, SP, 32
    SET X, ZERO
    ADDI Y, SP, 40 ; existing zeroed timeval
    STW Y, [SP+16]
    CALL select
    LI B, 1
    BNE A, B, fail
    LDW A, [SP+32]
    LI B, 2
    BNE A, B, fail
    LI A, 2
    SET B, ZERO
    ADDI C, SP, 32
    SET X, ZERO
    ADDI Y, SP, 40 ; zeroed timespec
    STW Y, [SP+16]
    ADDI Y, SP, 56 ; temporary mask
    STW Y, [SP+20]
    CALL pselect
    LI B, 1
    BNE A, B, fail
    LDW A, [SP+32]
    LI B, 2
    BNE A, B, fail
    LI A, 1 ; AF_UNIX
    LI B, 0x80001 ; SOCK_STREAM | SOCK_CLOEXEC
    SET C, ZERO
    ADDI X, SP, 48
    CALL socketpair
    BNE A, ZERO, fail
    LI A, 0x00434241
    STW A, [SP+40]
    LDW A, [SP+48]
    ADDI B, SP, 40
    LI C, 3
    LI X, 0x4000 ; MSG_NOSIGNAL
    CALL send
    LI B, 3
    BNE A, B, fail
    STW ZERO, [SP+40]
    LDW A, [SP+52]
    ADDI B, SP, 40
    LI C, 3
    LI X, 2 ; MSG_PEEK
    CALL recv
    LI B, 3
    BNE A, B, fail
    LDW A, [SP+40]
    LI B, 0x00434241
    BNE A, B, fail
    LDW A, [SP+48]
    LI B, 1 ; SHUT_WR
    CALL shutdown
    BNE A, ZERO, fail
    LDW A, [SP+48]
    CALL close
    BNE A, ZERO, fail
    LDW A, [SP+52]
    CALL close
    BNE A, ZERO, fail
    LI A, 512 ; signal mask containing SIGUSR1
    STW A, [SP+32]
    STW ZERO, [SP+36]
    LI A, 2 ; SIG_SETMASK
    ADDI B, SP, 32
    SET C, ZERO
    CALL sigprocmask
    BNE A, ZERO, fail
    LI A, 10
    LA B, wake_signal
    CALL signal
    BNE A, ZERO, fail
    LI A, 10
    CALL raise
    BNE A, ZERO, fail
    ADDI A, SP, 36
    CALL sigsuspend
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 4 ; EINTR
    BNE A, B, fail
    LI A, 2
    SET B, ZERO
    ADDI C, SP, 40
    CALL sigprocmask
    BNE A, ZERO, fail
    LDW A, [SP+40]
    LI B, 512
    BNE A, B, fail
    LI A, 10
    CALL raise
    BNE A, ZERO, fail
    ADDI A, SP, 32
    ADDI B, SP, 40
    CALL sigwait
    BNE A, ZERO, fail
    LDW A, [SP+40]
    LI B, 10
    BNE A, B, fail
    LI A, 2
    ADDI B, SP, 36
    SET C, ZERO
    CALL sigprocmask
    BNE A, ZERO, fail
    ADDI A, SP, 32
    ADDI B, SP, 40
    CALL sigwait
    LI B, 22 ; EINVAL is the return value
    BNE A, B, fail
    LDW A, [SP+40]
    LI B, 10 ; Error leaves the result intact
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 4 ; errno remains EINTR from sigsuspend
    BNE A, B, fail
    LI A, 10 ; SIGUSR1
    LI B, 1 ; SIG_IGN
    CALL signal
    LA B, wake_signal
    BNE A, B, fail
    LI A, 10
    CALL raise
    BNE A, ZERO, fail
    CALL getuid
    BNE A, ZERO, fail
    CALL getegid
    BNE A, ZERO, fail
    LI A, 1042
    CALL seteuid
    BNE A, ZERO, fail
    CALL geteuid
    LI B, 1042
    BNE A, B, fail
    SET A, ZERO
    CALL seteuid
    BNE A, ZERO, fail
    LI A, 0x3f ; 077
    CALL umask
    BNE A, ZERO, fail
    SET A, ZERO
    CALL umask
    LI B, 0x3f
    BNE A, B, fail
    LI A, 12
    STW A, [SP+24]
    LI A, 34
    STW A, [SP+28]
    LI A, 2
    ADDI B, SP, 24
    CALL setgroups
    BNE A, ZERO, fail
    LI A, 2
    ADDI B, SP, 56
    CALL getgroups
    LI B, 2
    BNE A, B, fail
    LDW A, [SP+56]
    LI B, 12
    BNE A, B, fail
    LDW A, [SP+60]
    LI B, 34
    BNE A, B, fail
    SET A, ZERO
    SET B, ZERO
    CALL setgroups
    BNE A, ZERO, fail
    ; Independently call fork/waitpid using C ABI registers and stack storage.
    CALL fork
    BEQ A, ZERO, child
    LI B, -1
    BEQ A, B, fail
    SET I, A
    ADDI B, SP, 16
    SET C, ZERO
    SET A, ZERO ; Wait for any child in the caller's group.
    CALL waitpid
    BNE A, I, fail
    LDW A, [SP+16]
    LI B, 18176
    BNE A, B, fail
    ADDI A, SP, 16
    CALL wait
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 10
    BNE C, B, fail
    LDW A, [SP+16]
    LI B, 18176
    BNE A, B, fail

    SET A, ZERO
    ADDI B, SP, 20
    CALL tcgetattr
    BNE A, ZERO, fail
    LDW A, [SP+32]
    ANDI A, A, 1
    BEQ A, ZERO, fail
    LDBU A, [SP+44]
    LI B, 0x1c ; default VQUIT
    BNE A, B, fail
    LI A, 66 ; IGNCR | IXOFF
    STW A, [SP+20]
    LI A, 2 ; ONLCR, without OPOST
    STW A, [SP+24]
    LI A, 256 ; ECHONL, without ICANON
    STW A, [SP+32]
    LI A, 33
    STB A, [SP+44]
    SET A, ZERO
    SET B, ZERO
    ADDI C, SP, 20
    CALL tcsetattr
    BNE A, ZERO, fail
    SET A, ZERO
    ADDI B, SP, 20
    CALL tcgetattr
    BNE A, ZERO, fail
    LI C, 66
    LDW A, [SP+20]
    BNE A, C, fail
    LI C, 2
    LDW A, [SP+24]
    BNE A, C, fail
    LDW A, [SP+32]
    LI C, 256
    BNE A, C, fail
    LDBU A, [SP+44]
    LI C, 33
    BNE A, C, fail
    LI A, 1
    CALL tcdrain
    BNE A, ZERO, fail
    LI A, 1
    SET B, ZERO ; TCOOFF
    CALL tcflow
    BNE A, ZERO, fail
    LI A, 1
    LI B, 1 ; TCOON
    CALL tcflow
    BNE A, ZERO, fail
    SET A, ZERO
    CALL isatty
    LI B, 1
    BNE A, B, fail
    LI A, -1
    CALL isatty
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 9
    BNE C, B, fail
    SET A, ZERO
    CALL tcgetsid
    LI B, 1 ; console session
    BNE A, B, fail
    SET A, ZERO
    CALL ctermid
    CALL check_tty_name
    ADDI A, SP, 80
    CALL ctermid
    ADDI B, SP, 80
    BNE A, B, fail
    CALL check_tty_name
    SET A, ZERO
    CALL ttyname
    CALL check_tty_name
    CALL __dcpu_errno_location
    STW ZERO, [A]
    LI A, -1
    CALL ttyname
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 9 ; EBADF set by ttyname
    BNE A, B, fail
    STW ZERO, [SP+80]
    SET A, ZERO
    ADDI B, SP, 80
    LI C, 8
    CALL ttyname_r
    LI B, 34 ; ERANGE returned directly
    BNE A, B, fail
    LDW A, [SP+80]
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 9 ; ttyname_r leaves errno alone
    BNE A, B, fail
    SET A, ZERO
    ADDI B, SP, 80
    LI C, 9
    CALL ttyname_r
    BNE A, ZERO, fail
    ADDI A, SP, 80
    CALL check_tty_name
    LI A, 93 ; _SC_TTY_NAME_MAX
    CALL sysconf
    LI B, 19
    BNE A, B, fail
    SET A, ZERO
    ADDI B, SP, 48
    CALL tcgetwinsize
    BNE A, ZERO, fail
    LDW A, [SP+48]
    LI B, 0x00500018 ; 24 rows, 80 columns
    BNE A, B, fail
    LI A, 0x00840028 ; 40 rows, 132 columns
    STW A, [SP+48]
    LI A, 1
    ADDI B, SP, 48
    CALL tcsetwinsize
    BNE A, ZERO, fail
    STW ZERO, [SP+48]
    SET A, ZERO
    ADDI B, SP, 48
    CALL tcgetwinsize
    BNE A, ZERO, fail
    LDW A, [SP+48]
    LI B, 0x00840028
    BNE A, B, fail
    SET A, ZERO
    LI B, 1 ; TCOFLUSH preserves input already received
    CALL tcflush
    BNE A, ZERO, fail
    SET A, ZERO
    LI B, -1
    CALL tcflush
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 22
    BNE C, B, fail
    LI A, -1
    SET B, ZERO
    SET C, ZERO
    CALL write
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 9
    BNE C, B, fail
    ; A zero-length read on stdin succeeds even with no UART data.
    SET A, ZERO
    SET B, ZERO
    SET C, ZERO
    CALL read
    BNE A, ZERO, fail
    ; Read one actual byte through the C ABI into stack storage.
    SET A, ZERO
    ADDI B, SP, 16
    LI C, 1
    CALL read
    LI B, 1
    BNE A, B, fail
    LDBU A, [SP+16]
    LI B, 255
    BNE A, B, fail
    SET A, ZERO
    LI B, 2 ; TCIOFLUSH
    CALL tcflush
    BNE A, ZERO, fail
    LA A, missing
    SET B, ZERO
    CALL open
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 2
    BNE C, B, fail
    ; C execve must walk two actual pointer vectors and preserve this process
    ; on ENOENT. The vectors are null-terminated arrays of 32-bit pointers.
    LA A, missing
    STW A, [SP+24]
    STW ZERO, [SP+28]
    LA B, environment
    STW B, [SP+32]
    STW ZERO, [SP+36]
    ADDI B, SP, 24
    ADDI C, SP, 32
    CALL execve
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 2
    BNE C, B, fail
    LI A, -1
    ADDI B, SP, 24
    ADDI C, SP, 32
    CALL fexecve
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 9
    BNE C, B, fail

    ; The pointer vectors for arguments 5 and 6 occupy stack slots 4 and 5.
    ADDI A, SP, 976
    CALL posix_spawnattr_init
    BNE A, ZERO, fail
    ADDI Y, SP, 24
    STW Y, [SP+16]
    ADDI Y, SP, 32
    STW Y, [SP+20]
    ADDI A, SP, 40
    LA B, missing
    SET C, ZERO
    ADDI X, SP, 976
    CALL posix_spawn
    BNE A, ZERO, fail
    LDW I, [SP+40]
    SET A, I
    ADDI B, SP, 16
    SET C, ZERO
    CALL waitpid
    BNE A, I, fail
    LDW A, [SP+16]
    LI B, 32512 ; Child-side ENOENT yields wait status 127 << 8.
    BNE A, B, fail

    ; execle consumes the list terminator and the following environment slot.
    LA A, missing
    LA B, missing
    SET C, B
    SET X, B
    STW B, [SP+16]
    STW ZERO, [SP+20]
    ADDI Y, SP, 32
    STW Y, [SP+24]
    CALL execle
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 2
    BNE C, B, fail

    LI A, 1
    SET C, ZERO
    SET X, ZERO
    STW ZERO, [SP+16]
    CALL lseek
    LI C, -1
    BNE A, C, fail
    BNE B, C, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 29
    BNE C, B, fail
    ; Read and write through the pair returned by the C pipe interface.
    ADDI A, SP, 40
    CALL pipe
    BNE A, ZERO, fail
    LDW A, [SP+44]
    LI B, 4
    BNE A, B, fail
    LA B, passed
    LI C, 1
    CALL write
    LI B, 1
    BNE A, B, fail
    LDW A, [SP+40]
    LI B, 3
    BNE A, B, fail
    ADDI B, SP, 16
    LI C, 1
    CALL read
    LI B, 1
    BNE A, B, fail
    LDBU A, [SP+16]
    LI B, 67
    BNE A, B, fail
    LDW A, [SP+40]
    CALL close
    BNE A, ZERO, fail
    LDW A, [SP+44]
    CALL close
    BNE A, ZERO, fail
    ; The C library consumes the variadic int only for commands that need it.
    ADDI A, SP, 40
    LI B, 0x80800 ; O_CLOEXEC | O_NONBLOCK
    CALL pipe2
    BNE A, ZERO, fail
    LDW A, [SP+40]
    LI B, 1 ; F_GETFD
    CALL fcntl
    LI B, 1 ; FD_CLOEXEC
    BNE A, B, fail
    LDW A, [SP+40]
    LI B, 2 ; F_SETFD
    LI C, 2 ; FD_CLOFORK
    CALL fcntl
    BNE A, ZERO, fail
    LDW A, [SP+40]
    LI B, 1 ; F_GETFD
    CALL fcntl
    LI B, 2
    BNE A, B, fail
    LDW A, [SP+44]
    LI B, 7
    LI C, 0x80000 ; O_CLOEXEC
    CALL dup3
    LI B, 7
    BNE A, B, fail
    LI B, 3 ; F_GETFL
    CALL fcntl
    LI B, 0x801 ; O_NONBLOCK | O_WRONLY
    BNE A, B, fail
    LI A, 7
    CALL close
    BNE A, ZERO, fail
    LDW A, [SP+40]
    CALL close
    BNE A, ZERO, fail
    LDW A, [SP+44]
    CALL close
    BNE A, ZERO, fail
    ; A regular read above eight bytes returns through the kernel buffer path.
    LA A, regular_file
    SET B, ZERO
    CALL open
    LI B, 3
    BNE A, B, fail
    ADDI B, SP, 48
    LI C, 20
    STW ZERO, [SP+64]
    CALL read
    LI B, 17
    BNE A, B, fail
    LDW A, [SP+48]
    LI B, 0x44434241
    BNE A, B, fail
    LDW A, [SP+56]
    LI B, 0x34333231
    BNE A, B, fail
    LDW A, [SP+64]
    LI B, 90
    BNE A, B, fail
    LA A, regular_file
    ADDI B, SP, 80
    CALL stat
    BNE A, ZERO, fail
    LDW A, [SP+112]
    LI B, 17
    BNE A, B, fail
    LDW A, [SP+116]
    BNE A, ZERO, fail
    LDW I, [SP+88]
    LI A, 3
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+88]
    BNE A, I, fail
    LDW A, [SP+112]
    LI B, 17
    BNE A, B, fail
    LI A, 3
    CALL close
    BNE A, ZERO, fail
    LA A, root_directory
    LI B, 0x10000
    CALL open
    LI B, 3
    BNE A, B, fail
    ADDI B, SP, 192
    LI C, 784
    LI X, 1
    CALL posix_getdents
    LI B, 784
    BNE A, B, fail
    LDW A, [SP+192]
    LI B, 1
    BNE A, B, fail
    LDW A, [SP+200]
    LI B, 0x40310
    BNE A, B, fail
    LDW A, [SP+208]
    LI B, 46
    BNE A, B, fail
    LA A, child_directory
    CALL chdir
    BNE A, ZERO, fail
    ADDI A, SP, 192
    LI B, 4
    CALL getcwd
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW C, [A]
    LI B, 34
    BNE C, B, fail
    ADDI A, SP, 192
    LI B, 5
    CALL getcwd
    ADDI B, SP, 192
    BNE A, B, fail
    LDW A, [SP+192]
    LI B, 0x6275732f
    BNE A, B, fail
    LDBU A, [SP+196]
    BNE A, ZERO, fail
    LI A, 3
    CALL fchdir
    BNE A, ZERO, fail
    ADDI A, SP, 192
    LI B, 2
    CALL getcwd
    ADDI B, SP, 192
    BNE A, B, fail
    LDBU A, [SP+192]
    LI B, 47
    BNE A, B, fail
    LDBU A, [SP+193]
    BNE A, ZERO, fail
    LI A, 3
    CALL close
    BNE A, ZERO, fail
    LA A, temp_file
    LI B, 0xc2 ; O_CREAT | O_EXCL | O_RDWR
    LI C, 0x1a0 ; 0640
    CALL open
    LI B, 3
    BNE A, B, fail
    LA B, passed
    LI C, 9
    CALL write
    LI B, 9
    BNE A, B, fail
    LI A, 3
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+84]
    LI B, 0x81a0 ; S_IFREG | 0640
    BNE A, B, fail
    LDW A, [SP+112]
    LI B, 9
    BNE A, B, fail
    ; Offset occupies C/X, length starts in slot 4, and advice is in slot 6.
    CALL __dcpu_errno_location
    LI B, 6
    STW B, [A]
    LI A, 3
    SET C, ZERO
    LI X, 1
    STW ZERO, [SP+16]
    STW ZERO, [SP+20]
    LI B, 3 ; POSIX_FADV_WILLNEED
    STW B, [SP+24]
    CALL posix_fadvise
    BNE A, ZERO, fail
    LI A, 3
    SET C, ZERO
    SET X, ZERO
    LI B, -1
    STW ZERO, [SP+16]
    STW B, [SP+20]
    STW ZERO, [SP+24] ; POSIX_FADV_NORMAL
    CALL posix_fadvise
    LI B, 22 ; EINVAL
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 6
    BNE A, B, fail
    ; The fourth argument is a 64-bit offset in stack slots 4–5.
    LI A, 3
    LA B, positioned
    LI C, 1
    LI X, 1
    STW X, [SP+16]
    STW ZERO, [SP+20]
    CALL pwrite
    LI B, 1
    BNE A, B, fail
    LI A, 3
    ADDI B, SP, 56
    LI C, 3
    STW ZERO, [SP+16]
    CALL pread
    LI B, 3
    BNE A, B, fail
    LDBU A, [SP+57]
    LI B, 88
    BNE A, B, fail
    LI A, 3
    ADDI B, SP, 56
    LI C, 1
    LI X, 1
    STW X, [SP+20]
    CALL pread
    BNE A, ZERO, fail
    LI A, 3
    SET C, ZERO
    SET X, ZERO
    LI B, 1
    STW B, [SP+16]
    CALL lseek
    LI C, 9
    BNE A, C, fail
    BNE B, ZERO, fail
    LI A, 3
    LI C, 5
    SET X, ZERO
    CALL ftruncate
    BNE A, ZERO, fail
    LA A, temp_file
    LA B, temp_alias
    CALL link
    BNE A, ZERO, fail
    LA A, temp_file
    LA B, temp_renamed
    CALL rename
    BNE A, ZERO, fail
    LA A, temp_alias
    CALL unlink
    BNE A, ZERO, fail
    LA A, temp_renamed
    CALL unlink
    BNE A, ZERO, fail
    LI A, 3
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+112]
    LI B, 5
    BNE A, B, fail
    LDW A, [SP+96]
    BNE A, ZERO, fail
    LI A, 3
    CALL close
    BNE A, ZERO, fail
    LA A, temp_directory
    LI B, 0x1e8 ; 0750
    CALL mkdir
    BNE A, ZERO, fail
    LA A, temp_directory
    LI B, 0x10000 ; O_DIRECTORY
    CALL open
    LI B, 3
    BNE A, B, fail
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+84]
    LI B, 0x41e8 ; S_IFDIR | 0750
    BNE A, B, fail
    LI A, 3
    LA B, relative_sub
    LI C, 0x1c0 ; 0700
    CALL mkdirat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_file
    LI C, 0xc2 ; O_CREAT | O_EXCL | O_RDWR
    LI X, 0x188 ; 0610
    CALL openat
    LI B, 4
    BNE A, B, fail
    LI A, 3
    LA B, relative_file
    ADDI C, SP, 80
    LI X, 0x100 ; AT_SYMLINK_NOFOLLOW
    CALL fstatat
    BNE A, ZERO, fail
    LDW A, [SP+84]
    LI B, 0x8188 ; S_IFREG | 0610
    BNE A, B, fail
    LI A, 3
    LA B, relative_file
    LI C, 0x1a0 ; 0640
    SET X, ZERO
    CALL fchmodat
    BNE A, ZERO, fail
    LI A, -34
    STW A, [SP+200]
    LI A, -1
    STW A, [SP+204]
    LI A, 567891234
    STW A, [SP+208]
    LI B, 0x3ffffffe ; UTIME_OMIT
    STW B, [SP+224]
    LI A, 4
    ADDI B, SP, 200
    CALL futimens
    BNE A, ZERO, fail
    LI A, 4
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+136]
    LI B, -34
    BNE A, B, fail
    LDW A, [SP+140]
    LI B, -1
    BNE A, B, fail
    LDW A, [SP+144]
    LI B, 567891234
    BNE A, B, fail
    LI A, 3
    LA B, relative_file
    SET C, ZERO
    SET X, ZERO
    CALL utimensat
    BNE A, ZERO, fail
    LI A, 4
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+84]
    LI B, 0x81a0 ; S_IFREG | 0640
    BNE A, B, fail
    LI A, 3
    LA B, relative_file
    LI C, 3
    LA X, relative_moved
    CALL renameat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_moved
    LI C, 3
    LA X, relative_alias
    LI Y, 0x400 ; AT_SYMLINK_FOLLOW
    STW Y, [SP+16]
    CALL linkat
    BNE A, ZERO, fail
    LA A, relative_moved
    LI B, 3
    LA C, relative_symbol
    CALL symlinkat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_symbol
    LI C, 1234
    LI X, 45
    LI Y, 0x100 ; AT_SYMLINK_NOFOLLOW
    STW Y, [SP+16]
    CALL fchownat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_symbol
    LI C, 4 ; R_OK
    LI X, 0x800 ; AT_EACCESS
    CALL faccessat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_symbol
    ADDI C, SP, 64
    LI X, 4
    CALL readlinkat
    LI B, 4
    BNE A, B, fail
    LDW A, [SP+64]
    LI B, 0x65766f6d ; "move"
    BNE A, B, fail
    LA A, temp_symbol
    ADDI B, SP, 80
    CALL lstat
    BNE A, ZERO, fail
    LDW A, [SP+84]
    LI B, 0xa1ff ; S_IFLNK | 0777
    BNE A, B, fail
    LDW A, [SP+100]
    LI B, 1234
    BNE A, B, fail
    LDW A, [SP+104]
    LI B, 45
    BNE A, B, fail
    LA A, temp_symbol
    CALL unlink
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_alias
    SET C, ZERO
    CALL unlinkat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_moved
    SET C, ZERO
    CALL unlinkat
    BNE A, ZERO, fail
    LI A, 3
    LA B, relative_sub
    LI C, 0x200 ; AT_REMOVEDIR
    CALL unlinkat
    BNE A, ZERO, fail
    LI A, 4
    CALL close
    BNE A, ZERO, fail
    LA A, temp_directory
    CALL rmdir
    BNE A, ZERO, fail
    LI A, 3
    ADDI B, SP, 80
    CALL fstat
    BNE A, ZERO, fail
    LDW A, [SP+96]
    BNE A, ZERO, fail
    LI A, 3
    CALL close
    BNE A, ZERO, fail
    LI A, 1
    CALL dup
    LI B, 3
    BNE A, B, fail
    LI A, 1
    CALL close
    BNE A, ZERO, fail
    LI A, 1
    SET B, ZERO
    SET C, ZERO
    CALL write
    LI B, -1
    BNE A, B, fail
    LI A, 3
    LI B, 2
    CALL dup2
    LI B, 2
    BNE A, B, fail
    LI A, 3
    CALL close
    BNE A, ZERO, fail
    LI A, 2
    LA B, passed
    LI C, 9
    CALL write
    LI B, 9
    BNE A, B, fail
    SET A, ZERO
    JMP done
child:
    LI A, 71
    CALL _exit
wake_signal:
    RET

fail:
    LI A, 1
done:
    SET EX, ZERO
    SYS
.size _start, .-_start
check_uname:
    STW L, [SP+64]
    CALL __dcpu_errno_location
    LI B, 6
    STW B, [A]
    ADDI A, SP, 81 ; struct utsname is byte-aligned
    CALL uname
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 6
    BNE A, B, fail
    ADDI A, SP, 81
    LA B, system_name
    CALL strcmp
    BNE A, ZERO, fail
    ADDI A, SP, 146
    LA B, machine_name
    CALL strcmp
    BNE A, ZERO, fail
    ADDI A, SP, 341
    LA B, machine_name
    CALL strcmp
    BNE A, ZERO, fail

    SET A, ZERO
    LI B, 8192
    LI C, 3 ; PROT_READ | PROT_WRITE
    LI X, 34 ; MAP_PRIVATE | MAP_ANONYMOUS
    LI Y, -1
    STW Y, [SP+16] ; fd
    STW ZERO, [SP+24] ; off_t
    STW ZERO, [SP+28]
    CALL mmap
    LI B, -1
    BEQ A, B, fail
    STW A, [SP+68]
    ADDI A, A, 4096
    LI B, 4096
    SET C, ZERO ; PROT_NONE
    CALL mprotect
    BNE A, ZERO, fail
    LDW A, [SP+68]
    ADDI A, A, 4092
    LI B, 0x12345678
    STW B, [A]
    CALL uname
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 14 ; EFAULT
    BNE A, B, fail
    LDW A, [SP+68]
    ADDI B, A, 4092
    LDW B, [B]
    LI C, 0x12345678
    BNE B, C, fail
    LI B, 8192
    CALL munmap
    BNE A, ZERO, fail
    LDW L, [SP+64]
    RET

check_tty_name:
    BEQ A, ZERO, fail
    LA B, tty_path
tty_byte:
    LDBU C, [A]
    LDBU X, [B]
    BNE C, X, fail
    BEQ X, ZERO, tty_done
    ADDI A, A, 1
    ADDI B, B, 1
    JMP tty_byte
tty_done:
    RET
.section .rodata
fifo_path:
    .asciz "/tmp/c-abi-fifo"
system_name:
    .asciz "DCPU-32"
machine_name:
    .asciz "dcpu32"
memory_mode:
    .asciz "w+"
tty_path:
    .asciz "/dev/tty"
passed:
    .ascii "C ABI ok\n"
positioned:
    .ascii "X"
missing:
    .asciz "/missing"
environment:
    .asciz "KEY=value"
regular_file:
    .asciz "/data"
root_directory:
    .asciz "/"
child_directory:
    .asciz "./sub"
temp_file:
    .asciz "/tmp/c-file"
temp_alias:
    .asciz "/tmp/c-alias"
temp_renamed:
    .asciz "/tmp/c-renamed"
temp_directory:
    .asciz "/tmp/c-directory"
relative_sub:
    .asciz "sub"
relative_file:
    .asciz "sub/file"
relative_moved:
    .asciz "moved"
relative_alias:
    .asciz "alias"
relative_symbol:
    .asciz "symbol"
temp_symbol:
    .asciz "/tmp/c-directory/symbol"
