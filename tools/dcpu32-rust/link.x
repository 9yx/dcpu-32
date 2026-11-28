OUTPUT_ARCH(riscv)
ENTRY(_start)
PHDRS {
  code PT_LOAD FLAGS(5);
  constants PT_LOAD FLAGS(4);
  writable PT_LOAD FLAGS(6);
}
SECTIONS {
  . = 0x00400000;
  .text : { KEEP(*(.text._start)) *(.text .text.*) } :code
  . = ALIGN(4096);
  .rodata : { *(.rodata .rodata.* .srodata .srodata.*) } :constants
  . = ALIGN(4096);
  .data : { *(.data .data.* .sdata .sdata.* .got .got.*) } :writable
  .bss (NOLOAD) : { *(.bss .bss.* .sbss .sbss.*) *(COMMON) } :writable
  .tdata : { *(.tdata .tdata.*) }
  .tbss (NOLOAD) : { *(.tbss .tbss.*) }
  .init_array : { KEEP(*(.preinit_array* .init_array* .ctors*)) }
  .fini_array : { KEEP(*(.fini_array* .dtors*)) }
  ASSERT(SIZEOF(.tdata) + SIZEOF(.tbss) == 0, "DCPU guest profile has no TLS runtime")
  ASSERT(SIZEOF(.init_array) + SIZEOF(.fini_array) == 0, "DCPU guest startup does not run constructor arrays")
  /DISCARD/ : { *(.eh_frame .eh_frame.* .comment .riscv.attributes .note.*) }
}
