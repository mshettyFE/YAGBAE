//! Deterministic policies for hardware behavior (outside the CPU) that GBATEK leaves undefined
//! or unknown. The hardware's counterpart of `cpu/unpredictable.rs`: with the `strict` feature,
//! every case panics instead (`strict_violation!`, at the crate root).

/// A DMA unit writing the DMA registers (`DMA_FIRST`–`DMA_LAST`), e.g. DMA3 copying over its
/// own `CNT_H`. GBATEK doesn't say what happens; hardware may keep an internal running flag
/// apart from the visible enable bit. The write happens as a CPU write would: a channel it
/// disables stops after this unit, a preempted one is dropped (`design/dma.md`, "Stopping a
/// channel").
pub(super) fn dma_writes_dma_registers(channel: usize, addr: u32) {
    strict_violation!("DMA{channel} writing the DMA registers at {addr:#010x} (unknown on hardware)");
}

/// An EEPROM command of `bits` bits that isn't one: not 9, 17, 73 or 81 bits, the wrong start
/// bits, or the other address width than the first command's. GBATEK doesn't say what the chip
/// does; it's ignored, and reads show the ready line.
pub(super) fn eeprom_invalid_command(bits: usize) {
    strict_violation!("EEPROM command of {bits} bits that isn't one (unknown on hardware)");
}

/// A write to Flash that no command expects: data written as if to SRAM, a broken unlock
/// sequence, an unknown command byte, a bank on a 64 KB chip. GBATEK doesn't say what the chip
/// does; the write is ignored, and the chip waits for a new command.
pub(super) fn flash_unexpected_write(offset: u32, value: u8) {
    strict_violation!("Flash write of {value:#04x} at {offset:#06x} that no command expects (unknown on hardware)");
}

/// A byte write to the GPIO port. GBATEK: "STRB opcodes are ignored", but asks "only in DS
/// mode?". Ignored.
pub(super) fn gpio_byte_write(offset: u32) {
    strict_violation!("byte write to the GPIO port at ROM offset {offset:#x} (unknown on hardware)");
}

/// An RTC command byte without the fixed `0110` prefix. GBATEK doesn't say what the chip does;
/// it ignores the rest of the transfer.
pub(super) fn rtc_invalid_command(command: u8) {
    strict_violation!("RTC command byte {command:#04x} without the 0110 prefix (unknown on hardware)");
}

/// A date or time written to the RTC that isn't one (a digit past 9, the 31st of April, an hour
/// past 11 in 12-hour mode...). GBATEK doesn't say; ignored.
pub(super) fn rtc_invalid_value(register: u8, data: &[u8]) {
    strict_violation!("RTC register {register} written with {data:02x?}, not a valid date or time (unknown on hardware)");
}
