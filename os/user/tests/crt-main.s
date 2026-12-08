; Independent C ABI main linked with the guest startup and C archives.
.text
.globl main
.type main,@function
main:
    ANDI C, SP, 15
    BNE C, ZERO, fail
    ADDI SP, SP, -64
    STW L, [SP+60]
    STW I, [SP+56]
    STW J, [SP+52]
    SET I, B
    BEQ I, ZERO, fail
    LA C, environ
    LDW C, [C]
    BEQ C, ZERO, fail
    BNE A, ZERO, from_exec

    LDW X, [I]
    BNE X, ZERO, fail
    LDW X, [C]
    BNE X, ZERO, fail
    LA A, path_name
    CALL getenv
    BNE A, ZERO, fail
    CALL formatted_abi
    CALL mapped_abi
    CALL heap_abi
    CALL directory_abi
    CALL realpath_abi
    CALL environment_abi
    CALL sysconf_abi
    CALL integer_abi
    CALL strings_abi
    CALL fnmatch_abi
    CALL nftw_abi
    LA A, boot_handler
    CALL atexit
    BNE A, ZERO, fail
    CALL fully_buffered_stdout
    BNE A, ZERO, fail
    CALL fork
    BEQ A, ZERO, exec_child
    SET J, A
    ADDI B, SP, 16
    SET C, ZERO
    CALL waitpid
    BNE A, J, fail
    LDW A, [SP+16]
    LI B, 18688 ; 73 << 8
    BNE A, B, fail

    CALL fork
    BEQ A, ZERO, immediate_child
    SET J, A
    ADDI B, SP, 16
    SET C, ZERO
    CALL waitpid
    BNE A, J, fail
    LDW A, [SP+16]
    LI B, 1280 ; 5 << 8
    BNE A, B, fail
    SET A, ZERO
    JMP return_from_main

exec_child:
    LA A, program_name
    STW A, [SP+20]
    LA A, first_arg
    STW A, [SP+24]
    STW ZERO, [SP+28]
    LA A, marker_env
    STW A, [SP+32]
    LA A, path_env
    STW A, [SP+36]
    LA A, empty_env
    STW A, [SP+40]
    STW ZERO, [SP+44]
    LA A, path
    ADDI B, SP, 20
    ADDI C, SP, 32
    CALL execve
    JMP fail

immediate_child:
    LA B, stdout
    LDW B, [B]
    LA A, skipped_output
    CALL fputs
    LI A, 5
    CALL _Exit

from_exec:
    LI X, 2
    BNE A, X, fail
    LDW X, [I+8]
    BNE X, ZERO, fail
    LDW X, [I]
    LDBU X, [X]
    LI A, 112 ; 'p'
    BNE X, A, fail
    LDW X, [C+12]
    BNE X, ZERO, fail
    LDW J, [C]
    ADDI J, J, 6 ; address of value after START=
    LA A, marker
    CALL getenv
    BNE A, J, fail
    LDBU A, [A]
    LI B, 103 ; 'g'
    BNE A, B, fail
    LA A, marker_prefix
    CALL getenv
    BNE A, ZERO, fail
    LA A, empty_name
    CALL getenv
    BEQ A, ZERO, fail
    LDBU A, [A]
    BNE A, ZERO, fail

    LDW A, [I+4]
    LDBU A, [A]
    LI B, 121 ; 'y'
    BEQ A, B, register_handlers
    LI B, 120 ; 'x'
    BNE A, B, fail
    LA A, second_arg
    STW A, [I+4]
    LA A, binary_name
    SET B, I
    CALL execvp
    JMP fail

register_handlers:
    CALL fully_buffered_stdout
    BNE A, ZERO, fail
    LA A, first_handler
    CALL atexit
    BNE A, ZERO, fail
    LA A, later_handler
    CALL atexit
    BNE A, ZERO, fail
    LI J, 30
fill:
    LA A, count_handler
    CALL atexit
    BNE A, ZERO, fail
    ADDI J, J, -1
    BNE J, ZERO, fill
    LA A, count_handler
    CALL atexit
    BEQ A, ZERO, fail
    LI A, 73
return_from_main:
    LDW J, [SP+52]
    LDW I, [SP+56]
    LDW L, [SP+60]
    ADDI SP, SP, 64
    RET
.size main, .-main

count_handler:
    LA B, callback_count
    LDW A, [B]
    ADDI A, A, 1
    STW A, [B]
    RET

later_handler:
    LA B, callback_count
    LDW A, [B]
    LI C, 30
    BNE A, C, fail
    LA A, count_handler
    ; Tail call atexit using the caller's argument home area.
    JMP atexit

first_handler:
    LA B, callback_count
    LDW A, [B]
    LI C, 31
    BNE A, C, fail
    LA B, stdout
    LDW B, [B]
    LA A, callbacks_ok
    JMP fputs

boot_handler:
    LA B, stdout
    LDW B, [B]
    LA A, boot_ok
    JMP fputs

fully_buffered_stdout:
    LA A, stdout
    LDW A, [A]
    SET B, ZERO
    SET C, ZERO ; _IOFBF
    LI X, 1024
    JMP setvbuf

formatted_abi:
    ADDI SP, SP, -64
    STW L, [SP+60]
    LI A, -1 ; -4294967297, low word
    STW A, [SP+16]
    LI A, -2 ; high word
    STW A, [SP+20]
    STW ZERO, [SP+24] ; double 2.5
    LI A, 1074003968
    STW A, [SP+28]
    LA A, print_buffer
    LI B, 32
    LA C, print_format
    LI X, 7
    CALL snprintf
    CALL check_formatted_bytes

    LI A, 7
    STW A, [SP+16]
    LI A, -1
    STW A, [SP+24]
    LI A, -2
    STW A, [SP+28]
    STW ZERO, [SP+32]
    LI A, 1074003968
    STW A, [SP+36]
    LA A, print_buffer
    LI B, 32
    LA C, print_format
    ADDI X, SP, 16
    CALL vsnprintf
    CALL check_formatted_bytes
    LDW L, [SP+60]
    ADDI SP, SP, 64
    RET

check_formatted_bytes:
    LI B, 17
    BNE A, B, fail
    LA X, print_buffer
    LA Y, print_expected
    LI C, 18
check_print_byte:
    LDBU A, [X]
    LDBU B, [Y]
    BNE A, B, fail
    ADDI X, X, 1
    ADDI Y, Y, 1
    ADDI C, C, -1
    BNE C, ZERO, check_print_byte
    RET

mapped_abi:
    ADDI SP, SP, -48
    STW L, [SP+44]
    STW I, [SP+40]
    LI A, -1
    STW A, [SP+16] ; fd
    STW ZERO, [SP+24] ; off_t, low word
    STW ZERO, [SP+28] ; high word
    SET A, ZERO
    LI B, 4096
    LI C, 3 ; PROT_READ | PROT_WRITE
    LI X, 34 ; MAP_PRIVATE | MAP_ANONYMOUS
    CALL mmap
    LI B, -1
    BEQ A, B, fail
    SET I, A
    LDW C, [I]
    BNE C, ZERO, fail
    LI B, 1
    LI C, 1 ; PROT_READ
    CALL mprotect
    BNE A, ZERO, fail
    SET A, I
    LI B, 4096
    CALL munmap
    BNE A, ZERO, fail
    LDW I, [SP+40]
    LDW L, [SP+44]
    ADDI SP, SP, 48
    RET

heap_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    LI A, -1 ; SIZE_MAX
    LI B, 2
    CALL calloc
    BNE A, ZERO, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 12 ; ENOMEM
    BNE A, B, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

directory_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    STW I, [SP+24]
    LA A, catalog_path
    CALL opendir
    BEQ A, ZERO, fail
    SET I, A
    CALL readdir
    BEQ A, ZERO, fail
    LDBU B, [A+16]
    LI C, 46 ; '.'
    BNE B, C, fail
    LDBU B, [A+17]
    BNE B, ZERO, fail
    SET A, I
    CALL closedir
    BNE A, ZERO, fail
    LDW I, [SP+24]
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

realpath_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    LA A, unnormalized_catalog
    SET B, ZERO
    CALL realpath
    BEQ A, ZERO, fail
    LDW B, [A]
    LI C, 1952539439 ; "/cat" in little endian
    BNE B, C, fail
    LDW B, [A+4]
    LI C, 1735355489 ; "alog" in little endian
    BNE B, C, fail
    LDBU B, [A+8]
    BNE B, ZERO, fail
    CALL free
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

environment_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    LA A, env_key
    LA B, env_value
    LI C, 1
    CALL setenv
    BNE A, ZERO, fail
    LA A, env_key
    CALL getenv
    BEQ A, ZERO, fail
    LDBU B, [A]
    LI C, 97 ; 'a'
    BNE B, C, fail
    STW A, [SP+20]
    LA A, env_key
    CALL secure_getenv
    LDW B, [SP+20]
    BNE A, B, fail
    LI B, 0x00623d4b ; "K=b\0"
    STW B, [SP+16]
    ADDI A, SP, 16
    CALL putenv
    BNE A, ZERO, fail
    LI B, 99 ; 'c'
    STB B, [SP+18]
    LA A, env_key
    CALL getenv
    ADDI C, SP, 18
    BNE A, C, fail
    LDBU A, [A]
    LI B, 99
    BNE A, B, fail
    LA A, env_key
    CALL unsetenv
    BNE A, ZERO, fail
    LA A, env_key
    CALL getenv
    BNE A, ZERO, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

sysconf_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    CALL __dcpu_errno_location
    LI B, 77
    STW B, [A]
    LI A, 51 ; _SC_PAGESIZE
    CALL sysconf
    LI B, 4096
    BNE A, B, fail
    LI A, 50 ; _SC_OPEN_MAX
    CALL sysconf
    LI B, 32
    BNE A, B, fail
    LI A, 89 ; _SC_THREADS
    CALL sysconf
    LI B, 202405
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 77
    BNE A, B, fail
    SET A, ZERO ; invalid selector
    CALL sysconf
    LI B, -1
    BNE A, B, fail
    CALL __dcpu_errno_location
    LDW A, [A]
    LI B, 22 ; EINVAL
    BNE A, B, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

integer_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    CALL __dcpu_errno_location
    STW A, [SP+20]
    LI C, 17
    STW C, [A]

    LA A, integer_hex
    ADDI B, SP, 16
    SET C, ZERO
    CALL strtol
    LI C, -42
    BNE A, C, fail
    LDW A, [SP+16]
    LA C, integer_hex
    ADDI C, C, 7
    BNE A, C, fail
    LDW A, [SP+20]
    LDW A, [A]
    LI C, 17
    BNE A, C, fail

    LA A, integer_unsigned32
    SET B, ZERO
    LI C, 10
    CALL strtoul
    LI C, 1
    BNE A, C, fail
    LA A, integer_signed64
    ADDI B, SP, 16
    LI C, 10
    CALL strtoll
    BNE A, ZERO, fail
    LI C, 0x80000000
    BNE B, C, fail
    LDW A, [SP+16]
    LA C, integer_signed64
    ADDI C, C, 20
    BNE A, C, fail

    LA A, integer_overflow
    ADDI B, SP, 16
    LI C, 10
    CALL strtoull
    LI C, -1
    BNE A, C, fail
    BNE B, C, fail
    LDW A, [SP+16]
    LA C, integer_overflow
    ADDI C, C, 21
    BNE A, C, fail
    LDW A, [SP+20]
    LDW A, [A]
    LI C, 34 ; ERANGE
    BNE A, C, fail

    LA A, integer_hex
    SET B, ZERO
    LI C, 1
    CALL strtol
    BNE A, ZERO, fail
    LDW A, [SP+20]
    LDW A, [A]
    LI C, 22 ; EINVAL
    BNE A, C, fail

    LA A, integer_small
    CALL atoi
    LI C, 18
    BNE A, C, fail
    LA A, integer_small
    CALL atol
    LI C, 18
    BNE A, C, fail
    LA A, integer_large_decimal
    CALL atoll
    BNE A, ZERO, fail
    LI C, 1
    BNE B, C, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

fail:
    ADDI SP, SP, -16
    LI A, 79
    CALL _Exit

nftw_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    LA A, nftw_operand
    LA B, nftw_callback
    LI C, 1
    LI X, 1 ; FTW_PHYS
    CALL nftw
    LI B, 47
    BNE A, B, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

nftw_callback:
    BNE C, ZERO, fail ; FTW_F
    LDBU A, [A+9]
    LI C, 105 ; 'i'
    BNE A, C, fail
    LDW A, [B+4] ; st_mode
    LI C, 61440 ; S_IFMT
    AND A, A, C
    LI C, 32768 ; S_IFREG
    BNE A, C, fail
    LDW A, [X]
    LI C, 9
    BNE A, C, fail
    LDW A, [X+4]
    BNE A, ZERO, fail
    LI A, 47
    RET

strings_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    LA A, string_sample
    CALL strlen
    LI B, 3
    BNE A, B, fail
    ADDI A, SP, 16
    LA B, string_sample
    LI C, 6
    CALL stpncpy
    ADDI B, SP, 19
    BNE A, B, fail
    LDW A, [SP+16]
    LI B, 0x00636261 ; abc + NUL
    BNE A, B, fail
    LDHU A, [SP+20]
    BNE A, ZERO, fail
    LI A, 22 ; EINVAL
    ADDI B, SP, 16
    LI C, 4
    CALL strerror_r
    LI B, 34 ; ERANGE
    BNE A, B, fail
    LDW A, [SP+16]
    LI B, 0x00766e49 ; Inv + NUL
    BNE A, B, fail
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

fnmatch_abi:
    ADDI SP, SP, -32
    STW L, [SP+28]
    STW I, [SP+24]
    LA I, fnmatch_cases
fnmatch_next:
    LDW A, [I]
    BEQ A, ZERO, fnmatch_done
    LDW B, [I+4]
    LDW C, [I+8]
    CALL fnmatch
    LDW B, [I+12]
    BNE A, B, fail
    ADDI I, I, 16
    JMP fnmatch_next
fnmatch_done:
    LDW I, [SP+24]
    LDW L, [SP+28]
    ADDI SP, SP, 32
    RET

.section .rodata
string_sample:
    .asciz "abc"
.p2align 2
fnmatch_cases:
    .long fnmatch_range, fnmatch_file, 16, 0
    .long fnmatch_range, fnmatch_file, 0, 1
    .long fnmatch_any, fnmatch_hidden, 5, 1
    .long fnmatch_dot, fnmatch_hidden, 5, 0
    .long fnmatch_escape, fnmatch_star, 0, 0
    .long fnmatch_escape, fnmatch_star, 2, 1
    .long 0
fnmatch_range:
    .asciz "FILE.[a-z]"
fnmatch_file:
    .asciz "file.Q"
fnmatch_any:
    .asciz "path/*"
fnmatch_dot:
    .asciz "path/.*"
fnmatch_hidden:
    .asciz "path/.hidden"
fnmatch_escape:
    .byte 92, 42, 0
fnmatch_star:
    .asciz "*"
nftw_operand:
    .asciz "/catalog/item-00"
integer_hex: .asciz "  -0X2a!"
integer_unsigned32: .asciz "-4294967295"
integer_signed64: .asciz "-9223372036854775808!"
integer_overflow: .asciz "-18446744073709551616!"
integer_small: .asciz "  +18!"
integer_large_decimal: .asciz "4294967296"
env_key:       .asciz "K"
env_value:     .asciz "a"
catalog_path:  .asciz "/catalog"
unnormalized_catalog: .asciz "///catalog/./"
path:          .asciz "/bin/crt-test"
binary_name:   .asciz "crt-test"
program_name:  .asciz "p"
first_arg:     .asciz "x"
second_arg:    .asciz "y"
path_name:     .asciz "PATH"
path_env:      .asciz "PATH=/bin"
marker:        .asciz "START"
marker_prefix: .asciz "STAR"
marker_env:    .asciz "START=guest"
empty_name:    .asciz "EMPTY"
empty_env:     .asciz "EMPTY="
callbacks_ok:  .asciz "callbacks ok\n"
boot_ok:       .asciz "crt ok\n"
skipped_output: .asciz "unexpected _Exit flush\n"
print_format:   .asciz "%d:%lld:%.1f"
print_expected: .asciz "7:-4294967297:2.5"

.bss
.balign 4
callback_count: .zero 4
print_buffer: .zero 32
