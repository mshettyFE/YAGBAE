# CPU Execute

How the execute stage is structured, and how it gets validated.

## Status

Complete for both instruction sets: every ARM class and all 19 THUMB formats execute.
Validated by layers 1–6 below. jsmolka's `arm.gba` and `thumb.gba` both pass.

Where things live (`yagbae-core/src/cpu/`):

| File | Contents |
|---|---|
| `cpu.rs` | `CPU`, `step`, `reset`, fetch, `flush_pipeline`, exceptions, dispatch, register helpers |
| `condition.rs`, `shifter.rs`, `alu.rs` | pure functions: condition check, barrel shifter, ALU + flags |
| `data_processing.rs`, `branch.rs`, `transfer.rs`, `block_transfer.rs`, `multiply.rs`, `psr_transfer.rs` | one executor per ARM instruction class |
| `thumb.rs` | THUMB: routes most formats onto the ARM executors |
| `unpredictable.rs` | every unpredictable case and the behavior chosen for it |

## Pipeline and PC 

- 3-stage pipeline (fetch, decode, execute). Decode has no side effects, so it is not modelled
  as its own stage: opcodes are stored when fetched and decoded when executed.
- `pipeline[0]` = next opcode to execute, `pipeline[1]` = the one fetched after it.
- R15 always holds the address of the *next fetch* = executing instruction + 8 (ARM) / + 4 (THUMB).
  Instructions read PC with no special case.
- `step` order:
    1. If `irq` asserted and CPSR I clear: enter IRQ exception, flush, done.
    2. Shift pipeline, fetch next opcode at PC (hardware fetches in the first cycle of the
       instruction, before its data accesses).
    3. Execute `pipeline[0]`.
    4. Advance PC by the instruction size, unless execute flushed the pipeline.
- Any write to PC calls `flush_pipeline`: N fetch at target, S fetch at target + size,
  PC = target + 2 * size. For exception return, restore CPSR from SPSR *before* flushing.
- `reset` = register reset state + `flush_pipeline` (reset behaves like a branch to 0).
  No NOP prefill: the first `step` executes the real instruction at 0.

## Fetch access type (`next_fetch`)

- After a fetch: `Seq`. After a data access (load, store, LDM/STM, SWP): `NonSeq`.
  After a flush: first refill fetch `NonSeq`, second `Seq`. Internal cycles: unchanged.
- What an access *costs* (128 KB ROM boundaries, prefetch buffer, WAITCNT) is the bus's job.

## Execute stage

- `execute(bus, opcode, thumb)`: check condition (ARM only; THUMB only has conditional
  branches), decode with `decode_arm` / `decode_thumb`, dispatch on the instruction enum.
- Condition check first: a failing condition does nothing except a small cycle cost.
 Rules that are easy to forget:
    - Loads/stores set `next_fetch = NonSeq`.
    - Data processing with S and Rd = PC copies SPSR into CPSR (exception return), but only
      for operations that write Rd. Compares with Rd = PC are unpredictable (see below).
    - LDM with `^`: with PC in list = SPSR -> CPSR; without PC = User-mode registers.
    - PC as an operand reads + 8, but + 12 when the shift amount comes from a register.
    - THUMB ALU instructions always set flags.
    - **Every write to PC must refill the pipeline.** Paths that write PC: data processing
      (`flush_pipeline`), loads/LDM (`finish_load` / block transfer), branches, exceptions, and
      `write_results` (multiplies, SWP, MRS). Base writeback never writes PC
      (`write_back_base`). The burn-in's invariant 2 exists to catch new paths that forget.

## Unpredictable and unverified behavior

Unpredictable cases (the ARM manual leaves the result open). All live in `unpredictable.rs`;
each picks a deterministic behavior and panics under the `strict` feature.

| Case | Behavior chosen |
|---|---|
| SPSR read / write in USR or SYS (no SPSR exists) | read 0, write ignored |
| invalid mode bits written to the CPSR | keep the current mode |
| halfword "store" with a signed kind (L = 0, SH = 10/11) | does nothing |
| load/store writeback with Rn = PC (single and block) | writeback skipped |
| MSR changing the T bit | T kept |
| compare (TST/TEQ/CMP/CMN) with S and Rd = PC | CPSR = SPSR (mode, flags, T), no pipeline refill. A T change leaves execution incoherent, as on hardware; the burn-in ends a run there |
| multiply, SWP or MRS with PC as a destination | value written to PC, treated as a branch |
| ARM condition NV (`0b1111`; reserved on ARMv4, reused by ARMv5 for unconditional instructions) | treated as "never": the instruction does nothing |

Not routed through `unpredictable.rs` but also unverified: BX to an ARM address with bit 1
set (`flush_pipeline` aligns it down), and opcodes in the PSR-transfer / extension spaces that
aren't a defined instruction (decoded as `Undefined`).

ARM7TDMI behavior taken from GBATEK / hardware tests rather than ARM's documentation, so the
first things to confirm with test ROMs:

- misaligned LDRH rotates by 8; misaligned LDRSH behaves like LDRSB
- empty LDM/STM list transfers R15 and moves Rn by 0x40 ; STM with
  Rn in the list stores the old base only if Rn is the lowest register
- MUL's C flag: architecturally meaningless, left unchanged here (the ARM7TDMI does set it
  to something)
- cycle counts: fetch/access-type/internal-cycle sequences follow the ARM manual's tables
  but haven't been compared with hardware

## Validation strategy

No external CPU implementation. Layers, cheapest and broadest first:

1. **Exhaustive condition evaluation**: all 16 conditions x 16 flag combinations against a
   table written from the ARM manual.
2. **Independent formulas**: check ALU carry/overflow with u64/i64 arithmetic, the barrel
   shifter against a deliberately simple bit-by-bit reference, multiplies against u64
   products. Random inputs. The main defense against bugs shared by THUMB and ARM.
3. **Whole-instruction-set sanity checks** (`cpu/sanity_checks.rs`): random memory (so random
   code), random registers in every bank, random SPSRs/flags/mode/state/PC; 20 steps per run.
   After every step:
    1. the step starts with one fetch, at the old PC, of the old state's width
    2. PC advanced by one instruction, or the step ends with the refill (N, S) of the target
    3. PC aligned
    4. CPSR mode bits valid
    5. banked registers and SPSRs of uninvolved modes untouched

   A panic in `step` also fails, so this doubles as the "nothing panics" check. Not run under
   `strict` (random opcodes hit unpredictable cases). Dropped from the original plan: a
   whole-ISA failing-condition check (`execute` checks the condition once, centrally, so unit
   tests cover it) and a determinism check (two fresh CPUs from one seed can't differ;
   revisit as a save-state round trip once save states exist).

   Running it:
    - `cargo test` runs 2,000 runs. `SANITY_RUNS`, `SANITY_SEED` override; `SANITY_RUN=r`
      replays one run.
    - Burn-in: `SANITY_COLLECT=1 SANITY_RUNS=… cargo test --release -p yagbae-core sanity -- --nocapture`
      runs on all cores (~350k runs/s on 20 cores), prints each new failure group as it's
      found plus progress every 10 s, and reports groups by (invariant, ARM/THUMB, class)
      with a replayable example each. `SANITY_REPORT=path` keeps the report in a file.
    - Randomness: one shared `test_rng` (ChaCha8, `rng_for(seed, run)` = one stream per
      run). A `(seed, run)` identifies a case only for a given version of the test code, so
      findings become fixed regression tests (`burn_in_findings_stay_fixed`).

   Findings so far, all invariant 2 (PC changed without a pipeline refill), all fixed: base
   writeback to PC in LDM/STM; compare with S + Rd = PC copying SPSR -> CPSR; multiply, SWP and
   MRS with PC as a destination. After the fixes: 50 million runs (1 billion steps), 0 failures.
   The compare case was later reverted to copying SPSR -> CPSR without a refill, because the
   test ROMs showed that's what hardware does. A step that switches ARM/THUMB state without a
   refill (only that case can) now ends the run as `Step::Incoherent` instead of failing.
4. **Spec unit tests** per instruction class, for clearly specified edge cases. Programs built
   with `test_asm`, run on `TestBus`, results checked via registers and `bus.transactions`.
5. **THUMB/ARM equivalence** (`cpu/thumb_arm_equivalence.rs`): every THUMB opcode with an
   exact ARM equivalent (45,705 of 65,536), from two random states each, must match its ARM
   equivalent. Catches THUMB-specific bugs; cannot catch bugs shared with the ARM path (that's
   layer 2). Its THUMB -> ARM table is itself checked against assembler output.
6. **Test ROMs** (`gba/rom_tests.rs`, ROMs in `yagbae-core/tests/roms/`): jsmolka's gba-tests
   (arm.gba, thumb.gba), run through `Gba::new` and whole frames. Each leaves the failing
   test's number (or 0) in a register; the harness reports it with its group, and on a pass
   requires the final branch-to-self. Both pass. Note: on failure the ROM prints via a BIOS call (`swi`), which
   never returns without a BIOS; the result register survives, which the harness relies on.
   `arm.gba` is skipped under `strict` (it tests an unpredictable case on purpose).
   armwrestler later (needs a display).

Decoder validation (separate from execution): exhaustive THUMB round trips, ARM round trips
over every class pattern, and a one-off comparison of classification and fields against
`objdump` (all canonical opcodes agree).

