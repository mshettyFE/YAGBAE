//! Whole-instruction-set sanity checks: run random instructions from random states and check
//! properties every step must have, whatever the instruction.
//!
//! - Invariants (checked after every step):
//!     1. The step starts with exactly one fetch, at the old PC, of the old state's width.
//!     2. Either PC advanced by one instruction, or the pipeline was flushed and the step ends
//!        with the two refill fetches (N, then S) of the new target.
//!     3. PC is aligned to the current instruction size.
//!     4. The CPSR's mode bits are a valid mode.
//!     5. Banked registers and SPSRs of modes not involved in the step are untouched. Involved:
//!        the mode before, the mode after, and User mode (which LDM/STM `^` can reach).
//!
//! Random opcodes hit unpredictable cases, which panic under `strict` by design, so these only
//! run without it.

#![cfg(not(feature = "strict"))]

use super::psr::Psr;
use super::test_rng::{rng_for, Rng, RngExt};
use super::registers::{Mode, Reg, RegisterAccess};
use super::CPU;
use crate::bus::test_bus::{TestBus, Transaction, Width};
use crate::bus::Access;

const MEMORY_SIZE: usize = 0x1000;
/// Runs in a normal `cargo test`. Override with environment variables:
/// - longer burn-in: `SANITY_RUNS=1000000 SANITY_SEED=42 cargo test --release -p gba-core sanity`
/// - replay one failing run: `SANITY_SEED=42 SANITY_RUN=2014 cargo test -p gba-core sanity`
const DEFAULT_RUNS: u64 = 2_000;
const DEFAULT_SEED: u64 = 0xDEC0_DE01;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}
const STEPS_PER_RUN: usize = 20;

const MODES: [Mode; 7] = [Mode::USR, Mode::FIQ, Mode::IRQ, Mode::SVC, Mode::ABT, Mode::UND, Mode::SYS];
const EXCEPTION_MODES: [Mode; 5] = [Mode::FIQ, Mode::IRQ, Mode::SVC, Mode::ABT, Mode::UND];

/// A random start: random memory, random registers in every bank, random
/// SPSRs, flags, mode, ARM/THUMB state and PC. Returns the CPU with its pipeline filled.
fn random_start(rng: &mut impl Rng) -> (CPU, TestBus) {
    let mut bus = TestBus::new(MEMORY_SIZE);
    let mut memory = vec![0; MEMORY_SIZE];
    rng.fill_bytes(&mut memory);
    bus.load(0, &memory);

    let mut cpu = CPU::default();
    for mode in MODES {
        for i in 0..15 {
            cpu.registers.write(Reg::from_index(i), mode, rng.next_u32());
        }
    }
    for mode in EXCEPTION_MODES {
        cpu.registers.set_spsr(mode, rng.next_u32());
    }

    let mut psr = Psr::from_bits(rng.next_u32(), Mode::USR); // random flags and masks
    psr.mode = MODES[rng.random_range(0..MODES.len())];
    psr.thumb = rng.random();
    cpu.set_status_register(psr);
    cpu.set_pc(rng.next_u32());
    cpu.flush_pipeline(&mut bus);
    (cpu, bus)
}

/// The registers that belong to `mode` alone (its banked registers), plus its SPSR.
fn banked_state(cpu: &CPU, mode: Mode) -> Vec<u32> {
    let banked: &[Reg] = match mode {
        Mode::FIQ => &[Reg::R8, Reg::R9, Reg::R10, Reg::R11, Reg::R12, Reg::SP, Reg::LR],
        Mode::USR | Mode::SYS => &[],
        _ => &[Reg::SP, Reg::LR],
    };
    let mut state: Vec<u32> = banked.iter().map(|&r| cpu.registers.read(r, mode)).collect();
    if EXCEPTION_MODES.contains(&mode) {
        state.push(cpu.registers.spsr(mode));
    }
    state
}

fn instruction_size(thumb: bool) -> u32 {
    if thumb { 2 } else { 4 }
}

fn fetch_width(thumb: bool) -> Width {
    if thumb { Width::Half } else { Width::Word }
}

/// Run one step and check every invariant. `context` describes the step for failure messages.
fn step_and_check(cpu: &mut CPU, bus: &mut TestBus, context: &str) {
    let before = cpu.status_register();
    let pc_before = cpu.pc();
    let opcode = cpu.pipeline[0];
    let others_before: Vec<(Mode, Vec<u32>)> = MODES.iter().map(|&m| (m, banked_state(cpu, m))).collect();
    bus.transactions.clear();

    cpu.step(bus, false);

    let after = cpu.status_register();
    let pc_after = cpu.pc();
    let context = format!("{context}: opcode {opcode:#010x} ({}), {:?} -> {:?}", if before.thumb { "THUMB" } else { "ARM" }, before, after);
    let reads: Vec<(u32, Width, Access)> = bus
        .transactions
        .iter()
        .filter_map(|t| match *t {
            Transaction::Read { addr, width, access, .. } => Some((addr, width, access)),
            _ => None,
        })
        .collect();

    // The step starts with its fetch at the old PC.
    let first = bus.transactions.first().copied();
    assert!(
        matches!(first, Some(Transaction::Read { addr, width, .. }) if addr == pc_before && width == fetch_width(before.thumb)),
        "1. first transaction should be the fetch at {pc_before:#x}: {first:?}\n{context}"
    );

    // PC advanced by one instruction, or the step ends with the refill of the new target.
    if cpu.pipeline_flushed {
        let size = instruction_size(after.thumb);
        let width = fetch_width(after.thumb);
        let expected = [(pc_after.wrapping_sub(2 * size), width, Access::NonSeq), (pc_after.wrapping_sub(size), width, Access::Seq)];
        assert!(reads.len() >= 3, "2. a flush needs the fetch plus two refill reads: {reads:x?}\n{context}");
        assert_eq!(reads[reads.len() - 2..], expected, "2. refill fetches\n{context}");
    } else {
        assert_eq!(pc_after, pc_before.wrapping_add(instruction_size(before.thumb)), "2. PC advance\n{context}");
        assert_eq!(after.thumb, before.thumb, "2. state changed without a flush\n{context}");
    }

    // PC aligned.
    assert_eq!(pc_after % instruction_size(after.thumb), 0, "3. PC {pc_after:#x} misaligned\n{context}");

    // Valid mode bits.
    assert!(Mode::from_bits(cpu.registers.cpsr()).is_some(), "4. invalid mode bits in CPSR {:#010x}\n{context}", cpu.registers.cpsr());

    // Uninvolved modes' banks untouched.
    for (mode, state_before) in others_before {
        let involved = mode == before.mode || mode == after.mode || matches!(mode, Mode::USR | Mode::SYS);
        if !involved {
            assert_eq!(banked_state(cpu, mode), state_before, "5. {mode:?} bank changed\n{context}");
        }
    }
}

#[test]
fn invariants_hold_for_random_instructions() {
    let seed = env_or("SANITY_SEED", DEFAULT_SEED);
    // Each run has its own stream, so one run can be replayed without the others.
    let runs = match std::env::var("SANITY_RUN").ok().and_then(|v| v.parse::<u64>().ok()) {
        Some(run) => run..run + 1,
        None => 0..env_or("SANITY_RUNS", DEFAULT_RUNS),
    };
    for run in runs {
        let (mut cpu, mut bus) = random_start(&mut rng_for(seed, run));
        for step in 0..STEPS_PER_RUN {
            step_and_check(&mut cpu, &mut bus, &format!("SANITY_SEED={seed} SANITY_RUN={run}, step {step}"));
        }
    }
}
