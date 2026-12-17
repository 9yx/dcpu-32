/* One pair of RX/RW windows for each dynamic image. */
PHDRS {
    code PT_LOAD FILEHDR PHDRS FLAGS(5);
    data PT_LOAD FLAGS(6);
    dynamic PT_DYNAMIC FLAGS(6);
    tls PT_TLS FLAGS(4);
}
SECTIONS {
    HIDDEN(base = DEFINED(app_main) ? 0x42000000 : 0);
    HIDDEN(capacity = DEFINED(app_main) ? 0x180000 : 0x80000);
    . = base + 0x1000;
    .text : { KEEP(*(.entry)) *(.text .text.*) } :code
    .plt : { *(.plt) } :code
    .rodata : { *(.rodata .rodata.*) } :code
    .dynsym : { *(.dynsym) } :code
    .hash : { *(.hash) } :code
    .dynstr : { *(.dynstr) } :code
    .rela.dyn : { *(.rela.dyn) } :code
    .rela.plt : { *(.rela.plt) } :code
    ASSERT(. <= base + capacity, "text exceeds RX window")
    .data (base + 0x200000) : { *(.data .data.* .process) BYTE(0) } :data
    .got : { *(.got .got.plt) } :data
    .dynamic : { *(.dynamic) } :data :dynamic
    .tdata : { *(.tdata .tdata.*) } :data :tls
    .tbss (NOLOAD) : { *(.tbss .tbss.*) } :data :tls
    .bss (NOLOAD) : { *(.bss .bss.*) } :data
    ASSERT(. <= base + 0x200000 + capacity, "data exceeds RW window")
    /DISCARD/ : { *(.eh_frame*) }
}
