//! Running small test programs: load, reset, set up, step.

use super::CPU;
use crate::bus::test_bus::TestBus;

/// Memory for test programs. Mirrored, so any address works.
pub const TEST_MEMORY_SIZE: usize = 0x1000;

/// Load `program` (ARM opcodes) at address 0, reset, apply `setup` (registers, flags, mode),
/// then run `steps` instructions with no interrupts.
pub fn run_arm(program: &[u32], steps: usize, setup: impl FnOnce(&mut CPU)) -> (CPU, TestBus) {
    let mut bus = TestBus::new(TEST_MEMORY_SIZE);
    bus.load_arm(0, program);
    let mut cpu = CPU::default();
    cpu.reset(&mut bus);
    setup(&mut cpu);
    bus.transactions.clear();
    for _ in 0..steps {
        cpu.step(&mut bus, false);
    }
    (cpu, bus)
}
