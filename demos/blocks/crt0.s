@ Startup for the YAGBAE Blocks demo: cartridge header, stacks, .data/.bss, IRQ handler.
@ The Nintendo logo area is left blank on purpose (it is Nintendo's artwork); the emulator's
@ default skip-boot start does not check it.

    .section .crt0, "ax"
    .arm
    .global _start
_start:
    b       reset
    .fill   156, 1, 0               @ 0x04: logo area, left blank
    .ascii  "YAGBAEBLOCKS"          @ 0xA0: title (12 bytes)
    .ascii  "YBLK"                  @ 0xAC: game code
    .ascii  "00"                    @ 0xB0: maker code
    .byte   0x96, 0, 0              @ 0xB2: fixed value, unit code, device type
    .fill   7, 1, 0                 @ 0xB5: reserved
    .byte   0                       @ 0xBC: version
    .byte   0                       @ 0xBD: header checksum (fix_header.py fills it in)
    .hword  0                       @ 0xBE: reserved

reset:
    msr     cpsr_c, #0xD2           @ IRQ mode, interrupts masked
    ldr     sp, =0x03007FA0
    msr     cpsr_c, #0x1F           @ System mode, interrupts unmasked (IME still 0)
    ldr     sp, =0x03007F00

    ldr     r0, =__data_lma
    ldr     r1, =__data_start
    ldr     r2, =__data_end
1:  cmp     r1, r2
    ldrlo   r3, [r0], #4
    strlo   r3, [r1], #4
    blo     1b

    ldr     r1, =__bss_start
    ldr     r2, =__bss_end
    mov     r3, #0
2:  cmp     r1, r2
    strlo   r3, [r1], #4
    blo     2b

    ldr     r0, =main
    mov     lr, pc
    bx      r0
3:  b       3b

@ Called by the BIOS (ARM state, r0-r3/r12/lr saved). Acknowledges every pending, enabled
@ interrupt and reports it to the BIOS so VBlankIntrWait returns.
    .global irq_handler
    .type   irq_handler, %function
irq_handler:
    mov     r0, #0x04000000
    ldr     r1, [r0, #0x200]        @ IE | IF << 16
    and     r1, r1, r1, lsr #16     @ IE & IF
    add     r2, r0, #0x200
    strh    r1, [r2, #2]            @ acknowledge in IF
    ldr     r2, =0x03007FF8         @ the BIOS's interrupt flags
    ldrh    r3, [r2]
    orr     r3, r3, r1
    strh    r3, [r2]
    bx      lr

    .pool
