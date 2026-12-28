ENTRY(reset)
SECTIONS {
  .vectors 0 : { KEEP(*(.vectors)) }
  .text 0x100 : { *(.text*) }
  .ARM.exidx : { *(.ARM.exidx*) }
  .bss 0x20000000 : { *(.bss*) }
}
