# CPU Execute

How the execute stage is structured, and how it gets validated.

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
- Implementation order (each with its tests before moving on):
    1. Condition evaluation
    2. Barrel shifter (shifter operand + carry-out, including amount-0 special cases)
    3. ALU + flags (data processing)
    4. Branches (B, BL, BX), exercising `flush_pipeline`
    5. Single data transfer, halfword transfer, swap (misaligned load rotation)
    6. Block transfer (LDM/STM, `^` forms, empty lists, base in list)
    7. Multiply / multiply long (flags, cycle counts by operand size)
    8. MRS / MSR (field mask, User-mode restrictions), SWI / undefined exceptions
    9. THUMB formats (most map onto the ARM implementations)
- Rules that are easy to forget:
    - Loads/stores set `next_fetch = NonSeq`.
    - Data processing with S and Rd = PC copies SPSR into CPSR (exception return).
    - LDM with `^`: with PC in list = SPSR -> CPSR; without PC = User-mode registers.
    - PC as an operand reads + 8, but + 12 when the shift amount comes from a register.
    - THUMB ALU instructions always set flags.

## Validation strategy

No external CPU implementation. Layers, cheapest and broadest first:

1. **Exhaustive condition evaluation**: all 16 conditions x 16 flag combinations against a
   table written from the ARM manual.
2. **Independent formulas**: check ALU carry/overflow with u64/i64 arithmetic, the barrel
   shifter against a deliberately simple bit-by-bit reference, multiplies against u64
   products. Random inputs. The main defense against bugs shared by THUMB and ARM.
3. **Whole-instruction-set sanity checks** (one shared harness of random states + single step):
    - Failing condition: every ARM opcode with a failing condition changes nothing except
      PC += 4, and makes exactly one bus access.
    - No panics: random opcodes from random states never panic (catches debug-mode overflow,
      out-of-range shifts and indices). Run without `strict`.
    - Invariants after every step: PC aligned, mode valid, at least one bus access, one fetch
      (three if PC was written), other banks/SPSRs untouched unless an exception was taken.
    - Determinism: the same start state twice gives the same result.
4. **Spec unit tests** per instruction class, for clearly specified edge cases. Programs built
   with `test_asm`, run on `TestBus`, results checked via registers and `bus.transactions`.
5. **THUMB/ARM equivalence** (`cpu/thumb_arm_equivalence.rs`, written, ignored until execute
   works): every THUMB opcode with an exact ARM equivalent, from random states, must match.
   Catches THUMB-specific bugs; cannot catch bugs shared with the ARM path (that's layer 2).
6. **Test ROMs**: jsmolka's gba-tests (arm.gba, thumb.gba) report the failing test number
   in a register, so they run before there is a PPU. armwrestler later (needs a display).

