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
//! Modes (environment variables):
//! - default: stop at the first violation, like any test.
//! - `SANITY_RUNS=n`, `SANITY_SEED=s`: how many runs, from which seed.
//! - `SANITY_RUN=r`: replay just run `r` (e.g. one taken from a report).
//! - `SANITY_COLLECT=1`: burn-in. Record every violation instead of stopping (a failing run is
//!   abandoned, since its state is invalid afterwards), run on all cores, and finish with a
//!   report grouped by (invariant, ARM/THUMB, instruction class). While running, it prints each
//!   new group the moment it's found and a progress line every 10 seconds (to see them live,
//!   pass `-- --nocapture`). `SANITY_REPORT=path` also writes the report to a file, rewritten
//!   every 10 seconds, so it always shows the current state. Panic messages are silenced while
//!   collecting, so filter to this test:
//!   `SANITY_COLLECT=1 SANITY_RUNS=10000000 cargo test --release -p yagbae-core sanity -- --nocapture`
//!
//! Random opcodes hit unpredictable cases, which panic under `strict` by design, so these only
//! run without it.

#![cfg(not(feature = "strict"))]

use super::CPU;
use super::decoder::{decode_arm, decode_thumb};
use super::psr::Psr;
use super::registers::{Mode, Reg, RegisterAccess};
use crate::bus::Access;
use crate::bus::Size;
use crate::bus::test_bus::{TestBus, Transaction};
use crate::test_rng::{Rng, RngExt, rng_for};

const MEMORY_SIZE: usize = 0x1000;
/// Runs in a normal `cargo test` (see the module docs for the environment variables).
const DEFAULT_RUNS: u64 = 2_000;
const DEFAULT_SEED: u64 = 0xDEC0_DE01;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}
const STEPS_PER_RUN: usize = 20;

const MODES: [Mode; 7] = [Mode::User, Mode::Fiq, Mode::Irq, Mode::Supervisor, Mode::Abort, Mode::Undefined, Mode::System];
const EXCEPTION_MODES: [Mode; 5] = [Mode::Fiq, Mode::Irq, Mode::Supervisor, Mode::Abort, Mode::Undefined];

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

    let mut psr = Psr::from_bits(rng.next_u32(), Mode::User); // random flags and masks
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
        Mode::Fiq => &[Reg::R8, Reg::R9, Reg::R10, Reg::R11, Reg::R12, Reg::SP, Reg::LR],
        Mode::User | Mode::System => &[],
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

fn fetch_size(thumb: bool) -> Size {
    if thumb { Size::Half } else { Size::Word }
}

/// The properties every step must have, numbered as in the module docs (1–5), plus "didn't
/// panic". Ordered by number, so reports list them in that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Invariant {
    /// `step` panicked.
    NoPanic,
    /// 1. The step starts with exactly one fetch, at the old PC, of the old state's width.
    FetchFirst,
    /// 2. PC advanced by one instruction, or the step ends with the refill of the new target.
    PcAdvanceOrRefill,
    /// 3. PC is aligned to the current instruction size.
    PcAligned,
    /// 4. The CPSR's mode bits are a valid mode.
    ValidMode,
    /// 5. Banked registers and SPSRs of modes not involved in the step are untouched.
    OtherBanksUntouched,
}

/// One broken invariant: which, on what instruction, and the details.
#[derive(Debug)]
struct Violation {
    invariant: Invariant,
    opcode: u32,
    thumb: bool,
    detail: String,
}

impl Violation {
    /// The decoded instruction's class, e.g. `BlockTransfer`.
    fn class(&self) -> String {
        let decoded = if self.thumb { format!("{:?}", decode_thumb(self.opcode as u16)) } else { format!("{:?}", decode_arm(self.opcode)) };
        decoded.chars().take_while(|c| c.is_alphanumeric()).collect()
    }

    fn decoded(&self) -> String {
        if self.thumb { format!("{:?}", decode_thumb(self.opcode as u16)) } else { format!("{:?}", decode_arm(self.opcode)) }
    }
}

/// Return early with a `Violation` of `invariant` (an `Invariant`) unless `cond` holds.
macro_rules! ensure {
    ($cond:expr, $invariant:expr, $ctx:expr, $($msg:tt)*) => {
        if !$cond {
            return Err(Violation { invariant: $invariant, opcode: $ctx.0, thumb: $ctx.1, detail: format!($($msg)*) });
        }
    };
}

/// How a step that broke no invariant left the CPU.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Coherent: the run can continue.
    Ok,
    /// Switched ARM/THUMB state without a pipeline refill. Only a compare with Rd = PC does that
    /// (`unpredictable::compare_with_pc_destination`, verified on hardware): execution goes on
    /// in the new state from a PC computed in the old one, so nothing after it is defined, and
    /// the run ends here rather than reporting the incoherence as a violation.
    Incoherent,
}

/// Run one step and check every invariant.
fn step_and_check(cpu: &mut CPU, bus: &mut TestBus) -> Result<Step, Violation> {
    let before = cpu.status_register();
    let pc_before = cpu.pc();
    let opcode = cpu.pipeline[0];
    let ctx = (opcode, before.thumb);
    let others_before: Vec<(Mode, Vec<u32>)> = MODES.iter().map(|&m| (m, banked_state(cpu, m))).collect();
    bus.transactions.clear();

    cpu.step(bus, false);

    let after = cpu.status_register();
    let pc_after = cpu.pc();
    let states = format!("{before:?} -> {after:?}");
    let reads: Vec<(u32, Size, Access)> = bus
        .transactions
        .iter()
        .filter_map(|t| match *t {
            Transaction::Read { addr, size, access, .. } => Some((addr, size, access)),
            _ => None,
        })
        .collect();

    // 1. The step starts with its fetch at the old PC.
    let first = bus.transactions.first().copied();
    let fetch_ok = matches!(first, Some(Transaction::Read { addr, size, .. }) if addr == pc_before && size == fetch_size(before.thumb));
    ensure!(fetch_ok, Invariant::FetchFirst, ctx, "first transaction should be the fetch at {pc_before:#x}: {first:?}; {states}");

    if !cpu.pipeline_flushed && after.thumb != before.thumb {
        return Ok(Step::Incoherent);
    }

    // 2. PC advanced by one instruction, or the step ends with the refill of the new target.
    if cpu.pipeline_flushed {
        let size = instruction_size(after.thumb);
        let width = fetch_size(after.thumb);
        let expected = [(pc_after.wrapping_sub(2 * size), width, Access::NonSeq), (pc_after.wrapping_sub(size), width, Access::Seq)];
        ensure!(reads.len() >= 3, Invariant::PcAdvanceOrRefill, ctx, "a flush needs the fetch plus two refill reads: {reads:x?}; {states}");
        ensure!(
            reads[reads.len() - 2..] == expected,
            Invariant::PcAdvanceOrRefill,
            ctx,
            "refill fetches {:x?}, expected {expected:x?}; {states}",
            &reads[reads.len() - 2..]
        );
    } else {
        let expected = pc_before.wrapping_add(instruction_size(before.thumb));
        ensure!(pc_after == expected, Invariant::PcAdvanceOrRefill, ctx, "PC {pc_after:#x} after the step, expected {expected:#x} (no flush); {states}");
    }

    // 3. PC aligned.
    ensure!(pc_after.is_multiple_of(instruction_size(after.thumb)), Invariant::PcAligned, ctx, "PC {pc_after:#x} misaligned; {states}");

    // 4. Valid mode bits.
    let cpsr = cpu.registers.cpsr();
    ensure!(Mode::from_bits(cpsr).is_some(), Invariant::ValidMode, ctx, "invalid mode bits in CPSR {cpsr:#010x}; {states}");

    // 5. Uninvolved modes' banks untouched.
    for (mode, state_before) in others_before {
        let involved = mode == before.mode || mode == after.mode || matches!(mode, Mode::User | Mode::System);
        let state_after = banked_state(cpu, mode);
        ensure!(
            involved || state_after == state_before,
            Invariant::OtherBanksUntouched,
            ctx,
            "{mode:?} bank changed: {state_before:x?} -> {state_after:x?}; {states}"
        );
    }
    Ok(Step::Ok)
}

/// Run `run` from `seed`: the random start, then `STEPS_PER_RUN` checked steps. Returns the
/// first violation (with the step it happened at), if any.
fn check_run(seed: u64, run: u64) -> Option<(usize, Violation)> {
    let (mut cpu, mut bus) = random_start(&mut rng_for(seed, run));
    for step in 0..STEPS_PER_RUN {
        let opcode = cpu.pipeline[0];
        let thumb = cpu.status_register().thumb;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step_and_check(&mut cpu, &mut bus)));
        let violation = match result {
            Ok(Ok(Step::Ok)) => continue,
            Ok(Ok(Step::Incoherent)) => return None,
            Ok(Err(violation)) => violation,
            Err(panic) => {
                let message = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "<non-string panic>".to_string());
                Violation { invariant: Invariant::NoPanic, opcode, thumb, detail: format!("step panicked: {message}") }
            }
        };
        return Some((step, violation));
    }
    None
}

/// What failures are grouped by in a burn-in report.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    invariant: Invariant,
    thumb: bool,
    /// The decoded instruction's class, e.g. `BlockTransfer`.
    class: String,
}

/// A failing run: where it failed and how.
#[derive(Debug)]
struct Failure {
    run: u64,
    step: usize,
    violation: Violation,
}

/// All failing runs in one group: how many, and the earliest as an example. Only that much is
/// kept, so memory stays bounded however long a burn-in runs.
#[derive(Debug)]
struct Group {
    count: u64,
    example: Failure,
}

type Groups = std::collections::BTreeMap<GroupKey, Group>;

/// Add a failing run to the shared groups. A failure starting a new group is printed right
/// away; within a group, the earliest run is kept as the example.
fn record(groups: &std::sync::Mutex<Groups>, seed: u64, failure: Failure) {
    use std::collections::btree_map::Entry;
    let v = &failure.violation;
    let key = GroupKey { invariant: v.invariant, thumb: v.thumb, class: v.class() };
    let mut groups = groups.lock().unwrap();
    match groups.entry(key) {
        Entry::Vacant(slot) => {
            let key = slot.key();
            let state = if key.thumb { "THUMB" } else { "ARM" };
            eprintln!(
                "new group: {:?} {state} {}: SANITY_SEED={seed} SANITY_RUN={} (step {}): opcode {:#010x} = {}",
                key.invariant,
                key.class,
                failure.run,
                failure.step,
                v.opcode,
                v.decoded()
            );
            slot.insert(Group { count: 1, example: failure });
        }
        Entry::Occupied(mut slot) => {
            let group = slot.get_mut();
            group.count += 1;
            if failure.run < group.example.run {
                group.example = failure;
            }
        }
    }
}

/// The burn-in report: groups, most frequent first, with an example of each and how to replay it.
fn report(seed: u64, runs: u64, groups: &Groups) -> String {
    let failing: u64 = groups.values().map(|g| g.count).sum();
    let mut sorted: Vec<(&GroupKey, &Group)> = groups.iter().collect();
    sorted.sort_by_key(|(key, group)| (std::cmp::Reverse(group.count), (*key).clone()));

    let mut out = format!("sanity burn-in: SANITY_SEED={seed}, {runs} runs x {STEPS_PER_RUN} steps: {failing} failing runs in {} groups\n", sorted.len());
    for (key, group) in sorted {
        let Failure { run, step, violation: v } = &group.example;
        let state = if key.thumb { "THUMB" } else { "ARM" };
        out += &format!("\n{:>10}x  {:?}  {state} {}\n", group.count, key.invariant, key.class);
        out += &format!("            e.g. SANITY_SEED={seed} SANITY_RUN={run} (step {step}): opcode {:#010x} = {}\n", v.opcode, v.decoded());
        out += &format!("            {}\n", v.detail);
    }
    out
}

#[test]
fn invariants_hold_for_random_instructions() {
    let seed = env_or("SANITY_SEED", DEFAULT_SEED);
    // Each run has its own stream, so one run can be replayed without the others.
    let runs = match std::env::var("SANITY_RUN").ok().and_then(|v| v.parse::<u64>().ok()) {
        Some(run) => run..run + 1,
        None => 0..env_or("SANITY_RUNS", DEFAULT_RUNS),
    };

    if std::env::var("SANITY_COLLECT").is_ok_and(|v| v == "1") {
        collect(seed, runs);
        return;
    }
    for run in runs {
        if let Some((step, v)) = check_run(seed, run) {
            panic!(
                "{:?} broken at SANITY_SEED={seed} SANITY_RUN={run}, step {step}: {} opcode {:#010x} = {}\n{}",
                v.invariant,
                if v.thumb { "THUMB" } else { "ARM" },
                v.opcode,
                v.decoded(),
                v.detail
            );
        }
    }
}

/// Burn-in: check every run on all cores, collecting violations, reporting progress live, then
/// a final report.
fn collect(seed: u64, runs: std::ops::Range<u64>) {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use std::time::{Duration, Instant};

    const PROGRESS_EVERY: Duration = Duration::from_secs(10);
    let total = runs.end - runs.start;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u64;
    let report_path = std::env::var("SANITY_REPORT").ok();
    let write_report = |text: &str| {
        if let Some(path) = &report_path {
            std::fs::write(path, text).unwrap_or_else(|e| panic!("writing {path}: {e}"));
        }
    };
    let groups = Mutex::new(Groups::new());
    let done = AtomicU64::new(0);
    let finished = AtomicBool::new(false);
    let started = Instant::now();

    eprintln!("sanity burn-in: SANITY_SEED={seed}, {total} runs x {STEPS_PER_RUN} steps on {threads} threads");
    let quiet = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {})); // caught panics are reported, not printed
    std::thread::scope(|scope| {
        // Progress: a status line and a fresh report every PROGRESS_EVERY until the workers finish.
        scope.spawn(|| {
            let mut last = Instant::now();
            while !finished.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
                if last.elapsed() < PROGRESS_EVERY {
                    continue;
                }
                last = Instant::now();
                let runs_done = done.load(Relaxed);
                let elapsed = started.elapsed().as_secs_f64();
                let rate = runs_done as f64 / elapsed;
                let remaining = (total - runs_done) as f64 / rate.max(1.0);
                let groups = groups.lock().unwrap();
                let failing: u64 = groups.values().map(|g| g.count).sum();
                eprintln!(
                    "[{elapsed:>6.0}s] {runs_done}/{total} runs ({:.1}%), {rate:.0} runs/s, ~{remaining:.0}s left; \
                     {failing} failing runs in {} groups",
                    100.0 * runs_done as f64 / total as f64,
                    groups.len()
                );
                write_report(&format!("IN PROGRESS: {runs_done} of {total} runs done\n{}", report(seed, runs_done, &groups)));
            }
        });

        let workers: Vec<_> = (0..threads)
            .map(|worker| {
                let (runs, groups, done) = (runs.clone(), &groups, &done);
                scope.spawn(move || {
                    for run in runs.skip(worker as usize).step_by(threads as usize) {
                        if let Some((step, violation)) = check_run(seed, run) {
                            record(groups, seed, Failure { run, step, violation });
                        }
                        done.fetch_add(1, Relaxed);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        finished.store(true, Relaxed);
    });
    std::panic::set_hook(quiet);

    let groups = groups.into_inner().unwrap();
    let report = report(seed, total, &groups);
    eprintln!("finished in {:.0}s", started.elapsed().as_secs_f64());
    write_report(&report);
    assert!(groups.is_empty(), "{report}");
}

/// The burn-in's findings, as fixed regression tests: one opcode per group, run once from a
/// fixed state (independent of the random streams), with flags chosen so its condition passes.
/// Each must satisfy every invariant.
#[test]
fn burn_in_findings_stay_fixed() {
    // (opcode, what it is, flags N Z C V that make its condition pass)
    let cases: [(u32, &str, [bool; 4]); 6] = [
        (0xB8EF_2283, "STMIALT PC!, {R0, R1, R7, R9, SP}^ (writeback to PC)", [true, false, false, false]),
        (0xE350_FA9B, "CMP R0, #0x09B00000 with Rd field = PC (S + Rd = PC on a compare)", [false; 4]),
        (0x40FF_0A9D, "SMLALSMI R0, PC, SP, R10 (RdHi = PC)", [true, false, false, false]),
        (0x801F_2E92, "MULSHI PC, R2, LR (Rd = PC)", [false, false, true, false]),
        (0x3103_FA0B, "MRSCC PC, CPSR (Rd = PC)", [false; 4]),
        (0xE10E_FB9F, "SWP PC, PC, [LR] (Rd = PC)", [false; 4]),
    ];
    for (opcode, asm, [n, z, c, v]) in cases {
        let mut bus = TestBus::new(MEMORY_SIZE);
        bus.load_arm(0, &[opcode]);
        let mut cpu = CPU::default();
        cpu.reset(&mut bus); // SVC mode
        // Large, distinct register values, so a result written to PC can't happen to equal the
        // PC the step would have had anyway (memory is mirrored, so they're all valid addresses).
        for i in 0..15 {
            cpu.write_reg(Reg::from_index(i), 0x9E37_79B9u32.wrapping_mul(i + 1));
        }
        let mut psr = cpu.status_register();
        psr.flags = super::psr::Flags { n, z, c, v };
        cpu.set_status_register(psr);
        // A THUMB, ABT-mode SPSR: what made the compare case switch state without a refill.
        cpu.registers.set_spsr(Mode::Supervisor, 0x0000_0037);

        let cond = decode_arm(opcode).cond();
        assert!(psr.flags.satisfies(cond), "{asm}: test setup must make {cond:?} pass");
        if let Err(v) = step_and_check(&mut cpu, &mut bus) {
            panic!("{asm} ({opcode:#010x}): {:?} broken: {}", v.invariant, v.detail);
        }
    }
}
