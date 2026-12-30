SECTIONS
{
    . = 0x00000000;
    .text : {
        KEEP(*(.text.entry))
        *(.text .text.*)
        *(.rodata .rodata.*)
    }
    /DISCARD/ : {
        *(.ARM.exidx* .ARM.extab* .comment .note* .eh_frame*)
    }
}
