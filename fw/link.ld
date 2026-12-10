/* The probe runs from DTCM: the IVT sits at 0x20000000 and the code right after it. */
MEMORY {
  DTCM (rwx) : ORIGIN = 0x20000040, LENGTH = 0x7FC0
}
ENTRY(_start)
SECTIONS {
  .text : {
    KEEP(*(.text.startup))
    *(.text*)
    *(.rodata*)
  } > DTCM
  .data : { *(.data*) } > DTCM
  .bss (NOLOAD) : { *(.bss*) *(COMMON) } > DTCM
}
