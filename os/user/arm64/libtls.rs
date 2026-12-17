//! Exercise the AArch64 initial-exec ABI without unstable Rust thread_local.
#![no_std]
core::arch::global_asm!(
    r#"
.section .tdata,"awT",@progbits
.balign 8
.global dcpu_counter
.type dcpu_counter,%tls_object
dcpu_counter:
.quad 41
.size dcpu_counter,8
.text
.global dcpu_increment
.type dcpu_increment,%function
dcpu_increment:
    adrp x0, :gottprel:dcpu_counter
    ldr x0, [x0, #:gottprel_lo12:dcpu_counter]
    mrs x1, tpidr_el0
    add x1, x1, x0
    ldr x0, [x1]
    add x0, x0, #1
    str x0, [x1]
    ret
.size dcpu_increment,.-dcpu_increment
"#
);
