//! Disassembly text: fixed examples per class and format, and (`--ignored`, needs the
//! `arm-none-eabi` toolchain) a round trip through the assembler over all THUMB opcodes and a
//! large sample of ARM ones.
//!
//! The ARM round trip is a fuzzer, scalable like `sanity_checks` (environment variables):
//! - `DISASM_OPCODES=n`: how many random opcodes (default 50,000); `DISASM_SEED=s`: from which
//!   seed.
//! - `DISASM_BATCH=n`: opcodes per assembler run (default 10,000). Batch `b` draws its opcodes
//!   from `rng_for(seed, b)`, so batches are independent: they run on all cores, and each is
//!   reproducible on its own.
//! - `DISASM_ALL=1`: instead of random opcodes, sweep every opcode in order, condition NV
//!   excepted (`0x0000_0000..0xF000_0000`, 4,026,531,840 opcodes; ~18 minutes in release on 20
//!   cores). `DISASM_FROM` / `DISASM_TO` (hex, `TO` exclusive) narrow the sweep, to try it on a
//!   small range or split it. Batches default to 100,000 opcodes here.
//! - `DISASM_REPORT=path`: also write the final report to a file.
//!
//! Progress is printed every 10 seconds (pass `-- --nocapture` to see it), e.g.
//! `DISASM_OPCODES=10000000 cargo test --release -p yagbae-core arm_reassembles -- --ignored --nocapture`

use super::*;
use crate::test_rng::{Rng, rng_for};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

fn arm(address: u32, opcode: u32) -> String {
    disassemble(address, opcode, false)
}

fn thumb(address: u32, opcode: u16) -> String {
    disassemble(address, opcode as u32, true)
}

/// One of each ARM class (opcodes from `as`; see the assembler round trip for the exhaustive
/// check).
#[test]
fn arm_examples() {
    let cases: [(u32, u32, &str); 26] = [
        (0, 0xE3B0_0101, "movs r0, #0x40000000"),
        (0, 0x1082_1203, "addne r1, r2, r3, lsl #4"),
        (0, 0xE042_1433, "sub r1, r2, r3, lsr r4"),
        (0, 0xE060_0040, "rsb r0, r0, r0, asr #32"),
        (0, 0xE001_0062, "and r0, r1, r2, rrx"),
        (0, 0xE351_0005, "cmp r1, #5"),
        (0, 0xE13C_000B, "teq r12, r11"),
        (0, 0xE15F_F000, "cmp pc, r0  @ rd field = pc"),
        (0, 0xE10F_0000, "mrs r0, cpsr"),
        (0, 0xE129_F000, "msr cpsr_fc, r0"),
        (0, 0xE368_F20F, "msr spsr_f, #0xf0000000"),
        (0, 0xE030_3291, "mlas r0, r1, r2, r3"),
        (0, 0xE0F1_0392, "smlals r0, r1, r2, r3"),
        (0, 0xE142_0091, "swpb r0, r1, [r2]"),
        (0, 0xE12F_FF1E, "bx lr"),
        (0, 0xE121_00B2, "strh r0, [r1, -r2]!"),
        (0, 0xE051_00D3, "ldrsb r0, [r1], #-3"),
        (0, 0xE591_0000, "ldr r0, [r1]"),
        (0, 0xE761_01C2, "strb r0, [r1, -r2, asr #3]!"),
        (0x74, 0xE59F_0008, "ldr r0, [pc, #8]  @ 0x00000084"),
        (0, 0xE8B0_000E, "ldmia r0!, {r1, r2, r3}"),
        (0, 0xE92D_4FF0, "stmdb sp!, {r4, r5, r6, r7, r8, r9, r10, r11, lr}"),
        (0, 0xE8FD_8001, "ldmia sp!, {r0, pc}^"),
        (0x8C, 0xEA00_000E, "b 0xcc"),
        (0x90, 0xEBFF_FFFC, "bl 0x88"),
        (0, 0xEF06_0000, "swi 0x60000  @ Div"),
    ];
    for (address, opcode, text) in cases {
        assert_eq!(arm(address, opcode), text, "{opcode:#010x}");
    }
    assert_eq!(arm(0, 0xE600_0010), ".word 0xe6000010", "undefined");
}

#[test]
fn thumb_examples() {
    let cases: [(u32, u16, &str); 13] = [
        (0, 0x2001, "movs r0, #1"),
        (0, 0x1888, "adds r0, r1, r2"),
        (0, 0x0848, "lsrs r0, r1, #1"),
        (0, 0x0008, "movs r0, r1"),
        (0, 0x4348, "muls r0, r1, r0"),
        (0, 0x4687, "mov pc, r0"),
        (0, 0xB500, "push {lr}"),
        (0, 0xBD01, "pop {r0, pc}"),
        (0, 0xB082, "sub sp, #8"),
        (0x100, 0xD0FE, "beq 0x100"),
        (0x102, 0x4801, "ldr r0, [pc, #4]  @ 0x00000108"),
        (0, 0xC001, "stmia r0!, {r0}"),
        (0, 0xDF06, "swi 0x6  @ Div"),
    ];
    for (address, opcode, text) in cases {
        assert_eq!(thumb(address, opcode), text, "{opcode:#06x}");
    }
    assert_eq!(thumb(0, 0xC801), "ldmia r0, {r0}", "Rb in a load's list: no writeback, no `!`");
    assert_eq!(thumb(0, 0xF000), "bl (1/2): lr = pc + 0x0");
    assert_eq!(thumb(0, 0xF802), "bl (2/2): pc = lr + 0x4");
}

// ---------------------------------------------------------------------------------------------
// Round trip through the assembler
// ---------------------------------------------------------------------------------------------

/// Where the round-trip programs are placed, so branch targets resolve as they do on the GBA.
const BASE: u32 = 0x0800_0000;

/// The round trip: opcodes disassembled, reassembled with GNU `as` (`.syntax unified`), linked
/// at `BASE`, and compared with the originals: the same bits, or bits that decode to the same
/// instruction (e.g. a different rotation of the same immediate). Lines `as` refuses are listed
/// by reason, for review: they should all be encodings with no valid syntax (unpredictable or
/// unrepresentable ones).
///
/// `cargo test -p yagbae-core reassembles -- --ignored --nocapture`. Skipped (passes) if the
/// `arm-none-eabi` toolchain isn't installed.
fn check_round_trip(name: &str, report: &Report) {
    let text = format!("{name}:\n{}", report.summary());
    eprintln!("{text}");
    if let Ok(path) = std::env::var("DISASM_REPORT") {
        std::fs::write(&path, &text).unwrap();
    }
    assert!(report.mismatches.is_empty(), "{name}: mismatches above");
}

/// Whether the assembler is installed; the round trips are skipped (pass) without it.
fn toolchain_available() -> bool {
    let found = Command::new("arm-none-eabi-as").arg("--version").output().is_ok();
    if !found {
        eprintln!("arm-none-eabi-as not found: skipping");
    }
    found
}

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Every THUMB opcode.
#[test]
#[ignore]
fn thumb_reassembles_to_the_same_instructions() {
    if !toolchain_available() {
        return;
    }
    let opcodes: Vec<u32> = (0..=0xFFFF).collect();
    check_round_trip("THUMB", &round_trip(&opcodes, true, "thumb"));
}

/// Random ARM opcodes, in independent batches across all cores (see the module docs).
#[test]
#[ignore]
fn arm_reassembles_to_the_same_instructions() {
    if !toolchain_available() {
        return;
    }
    let source = if std::env::var("DISASM_ALL").is_ok_and(|v| v == "1") {
        Source::Sweep { from: env_hex("DISASM_FROM", 0), to: env_hex("DISASM_TO", 0xF000_0000) }
    } else {
        Source::Random { seed: env_or("DISASM_SEED", 0xD15A_55E3u64), count: env_or("DISASM_OPCODES", 50_000u64) }
    };
    let total = source.len();
    let batch = env_or("DISASM_BATCH", source.default_batch()).max(1);
    let batches = total.div_ceil(batch);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()) as u64;
    eprintln!("ARM round trip: {source}, {total} opcodes in {batches} batches of up to {batch}, on {threads} threads");

    let next_batch = AtomicU64::new(0);
    let done = AtomicU64::new(0);
    let report = Mutex::new(Report { thumb: false, ..Report::default() });
    let started = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..threads.min(batches) {
            scope.spawn(|| {
                loop {
                    let b = next_batch.fetch_add(1, Ordering::Relaxed);
                    if b >= batches {
                        break;
                    }
                    let size = batch.min(total - b * batch);
                    let result = round_trip(&source.batch(b, batch, size), false, &format!("arm-{b}"));
                    report.lock().unwrap().merge(result);
                    done.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        // Progress, until every batch is in.
        scope.spawn(|| {
            let mut last = Instant::now();
            while done.load(Ordering::Relaxed) < batches {
                std::thread::sleep(Duration::from_millis(100));
                if last.elapsed() >= Duration::from_secs(10) {
                    last = Instant::now();
                    let (n, mismatches) = (done.load(Ordering::Relaxed), report.lock().unwrap().mismatches.len());
                    eprintln!("  {n}/{batches} batches, {mismatches} mismatches so far, {:.0}s", started.elapsed().as_secs_f64());
                }
            }
        });
    });
    eprintln!("finished in {:.0}s", started.elapsed().as_secs_f64());
    check_round_trip("ARM", &report.into_inner().unwrap());
}

/// Where the ARM round trip's opcodes come from. Either way, condition NV (0b1111) is left out:
/// it's reserved on ARMv4 and has no syntax, so a "bad instruction" refusal means a syntax bug.
enum Source {
    /// `count` random opcodes; batch `b` from `rng_for(seed, b)`.
    Random { seed: u64, count: u64 },
    /// Every opcode in `from..to`, in order.
    Sweep { from: u64, to: u64 },
}

impl Source {
    fn len(&self) -> u64 {
        match *self {
            Source::Random { count, .. } => count,
            Source::Sweep { from, to } => to.saturating_sub(from),
        }
    }

    /// Bigger batches for a sweep: fewer assembler runs over billions of opcodes.
    fn default_batch(&self) -> u64 {
        match self {
            Source::Random { .. } => 10_000,
            Source::Sweep { .. } => 100_000,
        }
    }

    /// Batch `b` (of `batch` opcodes each), holding `size` of them.
    fn batch(&self, b: u64, batch: u64, size: u64) -> Vec<u32> {
        let not_nv = |op: &u32| op >> 28 != 0xF;
        match *self {
            Source::Random { seed, .. } => {
                let mut rng = rng_for(seed, b);
                std::iter::repeat_with(|| rng.next_u32()).filter(not_nv).take(size as usize).collect()
            }
            Source::Sweep { from, .. } => {
                let start = from + b * batch;
                (start..start + size).map(|op| op as u32).filter(not_nv).collect()
            }
        }
    }
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Source::Random { seed, .. } => write!(f, "random, DISASM_SEED={seed:#x}"),
            Source::Sweep { from, to } => write!(f, "sweep of {from:#010x}..{to:#010x}"),
        }
    }
}

/// A hex environment variable (`0x` and `_` allowed), or `default`.
fn env_hex(name: &str, default: u64) -> u64 {
    match std::env::var(name) {
        Ok(v) => u64::from_str_radix(&v.trim_start_matches("0x").replace('_', ""), 16).unwrap_or_else(|_| panic!("{name}={v}: not hex")),
        Err(_) => default,
    }
}

#[derive(Default)]
struct Report {
    thumb: bool,
    total: usize,
    exact: usize,
    equivalent: usize,
    /// `(original, our text, what it assembled to)`.
    mismatches: Vec<(u32, String, u32)>,
    /// Refused lines by `as`'s error, with a count and the first example.
    refused: BTreeMap<String, (usize, u32, String)>,
}

impl Report {
    /// Add another batch's results into this one.
    fn merge(&mut self, other: Report) {
        self.total += other.total;
        self.exact += other.exact;
        self.equivalent += other.equivalent;
        self.mismatches.extend(other.mismatches);
        for (reason, (count, example, text)) in other.refused {
            self.refused.entry(reason).or_insert((0, example, text)).0 += count;
        }
    }

    /// The decoded instruction's variant name, e.g. `HalfwordTransfer`.
    fn kind_of(&self, opcode: u32) -> String {
        let debug = if self.thumb { format!("{:?}", decode_thumb(opcode as u16)) } else { format!("{:?}", decode_arm(opcode)) };
        debug.split(['(', ' ']).next().unwrap_or("?").to_string()
    }

    fn summary(&self) -> String {
        let mut out = format!(
            "  {} opcodes: {} reassembled exactly, {} equivalently, {} mismatched, {} refused\n",
            self.total,
            self.exact,
            self.equivalent,
            self.mismatches.len(),
            self.refused.values().map(|r| r.0).sum::<usize>()
        );
        // Grouped by the original's instruction kind, with a few examples each.
        let mut groups: BTreeMap<String, Vec<&(u32, String, u32)>> = BTreeMap::new();
        for mismatch in &self.mismatches {
            groups.entry(self.kind_of(mismatch.0)).or_default().push(mismatch);
        }
        for (kind, mismatches) in &groups {
            out += &format!("  MISMATCH x{} {kind}\n", mismatches.len());
            for (original, text, assembled) in mismatches.iter().take(3) {
                out += &format!("      {original:#010x} `{text}` -> {assembled:#010x}\n");
            }
        }
        for (reason, (count, example, text)) in &self.refused {
            out += &format!("  refused x{count}: {reason}   e.g. {example:#010x} `{text}`\n");
        }
        out
    }
}

/// Disassemble `opcodes`, reassemble them (in scratch directory `scratch`, unique per
/// concurrent run), and compare.
fn round_trip(opcodes: &[u32], thumb: bool, scratch: &str) -> Report {
    let size = if thumb { 2 } else { 4 };
    let mut lines: Vec<String> = opcodes.iter().enumerate().map(|(i, &op)| disassemble(BASE + (i * size) as u32, op, thumb)).collect();
    let texts = lines.clone();
    let (bytes, refused) = assemble(&mut lines, thumb, scratch);
    let mut report = Report { thumb, total: opcodes.len(), ..Report::default() };
    for (index, reason) in &refused {
        let entry = report.refused.entry(reason.clone()).or_insert((0, opcodes[*index], texts[*index].clone()));
        entry.0 += 1;
    }
    for (i, &original) in opcodes.iter().enumerate() {
        if refused.contains_key(&i) {
            continue;
        }
        let assembled =
            if thumb { u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]) as u32 } else { u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap()) };
        if assembled == original {
            report.exact += 1;
        } else if equivalent(original, assembled, thumb) {
            report.equivalent += 1;
        } else {
            report.mismatches.push((original, texts[i].clone(), assembled));
        }
    }
    report
}

/// Whether two opcodes are the same instruction in different encodings.
fn equivalent(a: u32, b: u32, thumb: bool) -> bool {
    if thumb { normalized_thumb(a as u16) == normalized_thumb(b as u16) } else { normalized(a) == normalized(b) }
}

/// A THUMB opcode decoded, with the forms `as` prefers substituted for equivalent ones that
/// encode the same operation differently:
/// - `adds rd, rd, #imm` (format 2) -> `adds rd, #imm` (format 3), likewise `subs`;
/// - a high-register-format CMP of two low registers -> the ALU format's CMP;
/// - `ldmia rb, {rb}` (one register, no writeback) -> `ldr rb, [rb]`;
///
/// and BX's should-be-zero Rd field (only a comment) cleared.
fn normalized_thumb(opcode: u16) -> ThumbInstruction {
    use ThumbInstruction as T;
    match decode_thumb(opcode) {
        T::AddSubtract { subtract, operand: ThumbAddSubOperand::Immediate(imm), rs, rd } if rs == rd => {
            T::Immediate { op: if subtract { ThumbImmediateOp::Sub } else { ThumbImmediateOp::Add }, rd, imm }
        }
        T::HiRegister { op: ThumbHiRegisterOp::Cmp, rs, rd } if (rs as u8) < 8 && (rd as u8) < 8 => T::Alu { op: ThumbAluOp::Cmp, rs, rd },
        T::HiRegister { op: ThumbHiRegisterOp::Bx, rs, .. } => T::HiRegister { op: ThumbHiRegisterOp::Bx, rs, rd: Reg::R0 },
        T::MultipleTransfer { load: true, rb, registers } if registers == 1 << (rb as u8) => {
            T::LoadStoreImmediate { load: true, byte: false, offset: 0, rb, rd: rb }
        }
        other => other,
    }
}

/// An ARM opcode decoded, with what the syntax can't distinguish made canonical: rotated
/// immediates as their smallest rotation (`as` picks one; the value is what's written), the
/// should-be-zero fields given only as comments (compares' Rd, MOV/MVN's and MUL's Rn), and the
/// W bit of post-indexed halfword transfers (also only a comment).
fn normalized(opcode: u32) -> ArmInstruction {
    let canonical = |imm: RotatedImmediate| encodable(imm.rotated()).expect("came from a rotated immediate");
    let mut instruction = decode_arm(opcode);
    match &mut instruction {
        ArmInstruction::DataProcessing(_, i) => {
            if let ShifterOperand::Immediate(imm) = &mut i.operand2 {
                *imm = canonical(*imm);
                // `as` treats `add rd, pc, #x` as an address calculation and, for large x, writes
                // `sub rd, pc, #-x` instead: the same value modulo 2^32, and without S no flags
                // to tell them apart. So such an ADD compares as that SUB.
                if i.op == AluOp::Add
                    && i.rn == Reg::PC
                    && !i.set_flags
                    && let Some(negated) = encodable(imm.rotated().wrapping_neg())
                {
                    i.op = AluOp::Sub;
                    *imm = negated;
                }
            }
            match i.op {
                AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn => i.rd = Reg::R0,
                AluOp::Mov | AluOp::Mvn => i.rn = Reg::R0,
                _ => {}
            }
        }
        ArmInstruction::Msr(_, i) => {
            if let MsrOperand::Immediate(imm) = &mut i.operand {
                *imm = canonical(*imm);
            }
        }
        ArmInstruction::Multiply(_, i) if !i.accumulate => i.rn = Reg::R0,
        ArmInstruction::HalfwordTransfer(_, i) if !i.indexing.pre_index => i.indexing.writeback = false,
        _ => {}
    }
    instruction
}

/// `value` as a rotated immediate, at the smallest rotation (the one `as` picks), if it can be
/// one.
fn encodable(value: u32) -> Option<RotatedImmediate> {
    let rotate = (0..16).find(|r| value.rotate_left(2 * r) <= 0xFF)?;
    Some(RotatedImmediate { value: value.rotate_left(2 * rotate) as u8, rotate: rotate as u8 })
}

/// An `as` error message without its specifics (the quoted instruction, parenthesized values),
/// so refusals for the same reason group together.
fn refusal_reason(message: &str) -> String {
    let message = message.split(['`', '\'']).next().unwrap_or(message);
    let mut reason = String::new();
    let mut depth = 0;
    for c in message.chars() {
        match c {
            '(' => {
                depth += 1;
                if depth == 1 {
                    reason.push_str("(...)");
                }
            }
            ')' => depth -= 1,
            _ if depth == 0 => reason.push(c),
            _ => {}
        }
    }
    reason.trim().trim_end_matches("--").trim().to_string()
}

/// Lines of a `.s` file before the instructions.
const HEADER: usize = 2;

/// Assemble and link `lines` at `BASE`; return the code, and the lines `as` refused (index ->
/// error), which are replaced by same-size filler so every other line keeps its address.
fn assemble(lines: &mut [String], thumb: bool, scratch: &str) -> (Vec<u8>, BTreeMap<usize, String>) {
    let dir = scratch_dir(scratch);
    let (source, object, elf, binary) = (dir.join("code.s"), dir.join("code.o"), dir.join("code.elf"), dir.join("code.bin"));
    let filler = if thumb { ".short 0" } else { ".word 0" };
    let mut refused = BTreeMap::new();
    loop {
        let state = if thumb { ".thumb" } else { ".arm" };
        std::fs::write(&source, format!(".syntax unified\n{state}\n{}\n", lines.join("\n"))).unwrap();
        let output = Command::new("arm-none-eabi-as").args(["-mcpu=arm7tdmi", "-o"]).arg(&object).arg(&source).output().unwrap();
        if output.status.success() {
            break;
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut found = false;
        for line in stderr.lines().filter(|l| l.contains(": Error: ")) {
            // "path:LINE: Error: message"
            let (location, message) = line.split_once(": Error: ").unwrap();
            let Some(number) = location.rsplit(':').next().and_then(|n| n.parse::<usize>().ok()) else { continue };
            let index = number - HEADER - 1;
            let reason = refusal_reason(message);
            refused.insert(index, reason);
            lines[index] = filler.to_string();
            found = true;
        }
        assert!(found, "assembler failed without line errors:\n{stderr}");
    }
    let link = Command::new("arm-none-eabi-ld").arg(format!("-Ttext={BASE:#x}")).arg("-o").arg(&elf).arg(&object).output().unwrap();
    assert!(link.status.success(), "ld: {}", String::from_utf8_lossy(&link.stderr));
    let copy = Command::new("arm-none-eabi-objcopy").args(["-O", "binary", "-j", ".text"]).arg(&elf).arg(&binary).output().unwrap();
    assert!(copy.status.success(), "objcopy: {}", String::from_utf8_lossy(&copy.stderr));
    let code = std::fs::read(&binary).unwrap();
    // Many batches run per campaign: don't leave their files behind.
    let _ = std::fs::remove_dir_all(&dir);
    (code, refused)
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gba-disassembler-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
