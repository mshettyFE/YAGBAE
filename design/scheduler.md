# Time 

- Different components need to keep track of time/cycles passed (re Timers, CPU, DMA, PPU etc.) How should this be handled?
    - Should do catch up emulation: Run CPU until an device access happens, then catch up that device to the CPU
    - Problem with this: Timers need to be async from CPU and provide interrupts triggering CPU to stop. Can not do that with thi s design
- Combine CPU catchup with scheduler
    - As a side effect of r/w to a device, can calculate the exact cycle when an event needs to happen and put in priority queue
    - CPU runs ahead until the next event in the scheduler
        - One gotcha is that next event might be invalidated. Cure is to poll scheduler after each instruction happens 
        - Events can be invalidated, so need mechanism to identify and remove items from scheduler
        - keyboard/user input is real time, not cycle time, so need to add those events at a fixed frequency to scheduler
- Scheduler keeps track of absolute number of cycles which have passed

- The simplest way is just to update all of the devices after each CPU instruction elapses, then have a global counter keeping track of the total elapsed time.
    - TBH, this would be good enough at the GBA clock speeds and should be a first pass implementation

# Design

The queue, how it's filled, and how it's validated.

## Queue

Absolute time (`now: u64`) plus a queue of pending events. The queue is
separate from how it gets filled: devices either **predict** events ahead of time
(scheduling, the real mode) or **discover** them by counting cycles (polling, the reference
for validation). Consuming the queue is the same code either way.

```text
  scheduling: devices predict ("next LineEnd at t + 1232")  ─┐
                                                             ├─ push (time, Event) ─▶ queue
  polling:    devices count cycles, push when a condition    │
              hits, at `now`                                 ─┘
                                        queue ── pop due ──▶ on_event(event)  (effects, shared)
```

```rust
enum Event { Ppu(PpuEvent) /* later: Timer(TimerEvent), Apu(ApuEvent), Serial(...) */ }
enum PpuEvent { HBlankStart, LineEnd }

struct Scheduler {
    now: u64,
    queue: Vec<(u64, Event)>,   // sorted earliest first; small
}
```

- `schedule(event, at)` (scheduling mode): each `Event` value is in the queue at most once;
  scheduling it again replaces the old entry as the invalidation mechanism.
- `push(event, at)` (polling mode): keeps pending occurrences. Polling finds an every-line
  event once per line, and several lines can pass between sync points; replacing would lose
  all but the last.  Scheduling mode never has two pending, since a producer predicts
  the next occurrence only after handling the current one.
- `pop_due() -> Option<(u64, Event)>`: the earliest event with time <= `now`.
- **Ordering is `(time, rank)`**, with a fixed rank per `Event` kind. If events land at same 
    time, then Event declaration order breaks tie
- `Hardware::run_due_events()` pops and dispatches with a `match` on `Event`, calling the
  owning device's `on_event`.
- **Handlers vs producers.** A timed device (a `Clocked` implementor, see "Producers and
  consumers" below) splits into:
    - `on_event(event)`: the effects (set a flag, request an IRQ, trigger DMA). Shared by
      both modes. Never schedules anything itself; it may only ask for a follow-up event
      due now (`Signals::follow_up`, e.g. a count-up timer's overflow), an effect rather
      than a prediction, so both modes still run it identically.
    - `schedule_next(event, at)`: scheduling-mode producer, called after the handler;
      predicts the following events. Register writes that change timing (a timer's
      `CNT_H`: start, stop, prescaler) replace the pending event too (`timers.md`).
    - `poll()`: polling-mode producer, called every cycle; pushes the events whose condition
      hits now (e.g. dot counter reaches 960).
  If handlers scheduled their own next occurrence, polling mode would run the prediction
  too and the equivalence test would compare the prediction with itself.
- **Rescheduling uses the due time, not `now`**: `schedule_next(LineEnd, t)` schedules the
  next at `t + 1232`. Processing late (up to one instruction) never accumulates into drift.
- **When events run (the sync points)**: after every CPU instruction, after every DMA unit,
  and before any IO register access (by either master), so a mid-instruction `DISPSTAT` read
  sees up-to-date flags. Memory accesses (RAM, ROM) don't need it.
- Known inaccuracy: an interrupt raised mid-instruction is seen at the next instruction
  boundary, which is what the hardware does anyway.

## When the queue gets filled

**Scheduling mode**: ahead of time, at three kinds of moment only.

1. **Power-on / reset**: each timed device seeds its first events. The PPU schedules
   `HBlankStart` at 960 and `LineEnd` at 1232.
2. **After an event is handled**: the device's `schedule_next` predicts what follows, from
   the event's due time. `LineEnd` at `t` schedules `HBlankStart` at `t + 960` and the next
   `LineEnd` at `t + 1232`, so both of a line's events are anchored to the line's start and
   the PPU keeps two entries pending.
3. **Register writes that change timing**: e.g. a timer started, stopped, or given a new
   prescaler through `TMxCNT_H` replaces its pending overflow. (A new reload in `TMxCNT_L`
   doesn't: it's loaded at the next overflow, which stays where it was.) Writes that only change *effects* don't count:
   `DISPSTAT`'s IRQ enables and match line change what the PPU's handlers do, not when the
   PPU's events happen.

Nothing else fills it; ordinary memory accesses only advance `now`.

**Polling mode**: at the moment things happen, every cycle.

- Time advances in `Hardware::advance(cycles)`. In polling mode it walks one cycle at a time,
  calling every timed device's `poll()`.
- `poll()` advances the device's counter and, when a condition hits (dot counter reaches
  960), pushes the event stamped `now` (with `push`, not `schedule`).
- So the queue is usually empty: it only holds events that happened since the last sync
  point and are waiting to be popped there.

| | Scheduling | Polling |
|---|---|---|
| Event pushed | ahead of time, at the predicted time | when it happens, stamped `now` |
| Time decided by | arithmetic (`t + 960`) | counting cycles |
| Pending queue | a couple of entries per timed device | empty apart from events awaiting a sync point |
| Replacement | used: timing-changing writes replace predictions | never: nothing predicted, nothing stale |
| Cost | per event (2 per scanline for the PPU) | per cycle x per device |
| Role | what ships | the reference |

Identical in both: popped at the same sync points, same `(time, rank)` ordering, same
`run_due_events` dispatch, same `on_event` handlers.

## Producers and consumers

Which devices touch the scheduler. The test: **does something happen to the device at a time
that no bus access and no other event caused?** If so it must predict that time: a
**producer**, which schedules events. If everything it does reacts to a register write or
another device's event, it's a **consumer**: it implements effects and never touches the
queue.

Producers:

| Device | Events | Kind |
|---|---|---|
| PPU | `HBlankStart`, `LineEnd` (VBlank, VCount fall out of `LineEnd`) | periodic, from power-on |
| Timers 0–3 | overflow | one-shot from register writes (start schedules, stop cancels, a prescaler change reschedules); a running timer reschedules on overflow-reload |
| Sound (APU) | frame sequencer (512 Hz: length, envelope, sweep); sample output at the mix rate | periodic, while sound is enabled |
| Serial | transfer done | one-shot, from the `SIOCNT` start bit |

- **Periodic** producers reschedule themselves in `schedule_next`, from the due time.
- **Register-driven one-shots** are scheduled (or cancelled) by register writes; that's what
  replacement in `schedule` is for.
- **Counters are computed, not ticked**: a timer's counter value is
  `reload + (now - start) / prescaler` when read. Only the moments something *happens* are
  events; everything between is arithmetic.

Consumers (react only):

| Device | Reacts to |
|---|---|
| Interrupts | `request` from producers; register writes |
| DMA | PPU HBlank/VBlank, sound FIFO requests, `DMAxCNT` writes |
| Cascade timers (count-up) | the timer below's overflow; schedule nothing themselves |
| Sound FIFOs | timer overflows (pop a sample, may request DMA) |
| Keypad | host input, set between frames; IRQ checked when input or `KEYCNT` changes |

Not on the scheduler: wait states and the prefetch buffer (caught up lazily at the next ROM
access, like the timer counters), halt/stop (CPU states; the loop skips to `next_due()`), the
cartridge RTC (host time, read on demand).

### The `Clocked` trait (`hardware/clocked.rs`)

Producers implement it; consumers don't.

```rust
trait Clocked {
    type Event: Copy + Into<Event>;
    fn start(&mut self, scheduler: &mut Scheduler);                     // seed first events
    fn on_event(&mut self, event: Self::Event, signals: &mut Signals);  // effects only
    fn schedule_next(&mut self, event: Self::Event, at: u64, scheduler: &mut Scheduler);
    fn poll(&mut self, scheduler: &mut Scheduler);                      // polling mode, per cycle
}

struct Signals<'a> { interrupts: &'a mut Interrupts /* later: DMA triggers, FIFOs */ }
```

What the shape enforces:

- **Every producer has both modes**: `schedule_next` can't ship without `poll`, so no device
  silently escapes the equivalence test.
- **Handlers can't predict**: `on_event` gets `Signals` (the consumers, and one follow-up
  event due now), not the scheduler.
- **The polling harness is generic**: "for every producer, `poll`".

Decisions in it:

- **Per-device event types**: `Event` wraps one enum per producer (`Event::Ppu(PpuEvent)`).
  Each `on_event` matches only its own events, no `unreachable!` arms. The derived ordering
  still gives a fixed same-cycle rank: by device (variant order of `Event`), then by the
  device's own event. `run_due_events` keeps one `match`, an arm per device, so routing
  stays in one place.
- **A `Signals` context, not per-device arguments**: one trait signature means one parameter
  type. `Hardware` builds it by destructuring itself (`let Hardware { ppu, interrupts, .. } =
  self;`), which the borrow checker accepts. Costs a little narrowness (any producer can
  signal any consumer, where per-device signatures showed exactly which); fine, since signals
  only ever reach consumers, never other producers or memory.
- `clocked::dispatch(device, event, at, signals, scheduler)`: scheduling mode's handling of
  one event, `on_event` then `schedule_next`.

Same-cycle ranks only matter between producers, so the rank question becomes concrete when
timers arrive: a timer overflow and `HBlankStart` on the same cycle, which DMA trigger is seen
first?

## Validation: scheduler equivalence (polling reference)

- **Reference**: polling mode. Every timed device's `poll()` runs every cycle, counting
  (e.g. a PPU dot counter wrapping at 1232) and pushing events as their conditions hit.
  Obviously correct, slow.
- **Under test**: scheduling mode. `schedule_next` and register-write rescheduling, with
  their due-time arithmetic and replacement. Where the bugs will be: off-by-one due times,
  drift, an event that should have been replaced firing anyway.
- **Only the producers differ.** Both modes share the queue, its ordering, `run_due_events`
  and every `on_event` handler (above). So the test checks exactly the predicted times,
  not two copies of the effects.
- **Same sync points**: the polling version brings devices up to date exactly where the event
  version runs due events (after each CPU instruction, after each DMA unit, before IO
  accesses). Between those points no bus master can observe device state, so that's the only
  place the two must agree.
- **Compare the popped streams first**: if both producers are right, the two modes pop
  exactly the same sequence of `(time, Event)`. Log every pop in both modes and compare the
  logs: a predicted time that's off by one shows up at the first wrong pop, with both times
  printed, before it has had any effect on device state. The sharpest check, and the
  cheapest to diagnose.
- **Then compare state, not hashes**, as the end-to-end check (catches handlers whose effects
  depend on when they run): device state derives `PartialEq` + `Debug`; compare the two
  structs after **every step** and report the first divergence (step, instruction, field).
  Divergence spreads (one different `DISPSTAT` read and the programs branch apart), so only
  the first one is informative. CPU registers and device state every step; memory at the end.
- **Inputs** (the program decides what gets exercised):
    - the test ROMs: realistic `DISPSTAT` polling.
    - a random IO driver: random reads/writes of `DISPSTAT`, `IE`, `IF` (later timer
      reloads, DMA control) at random times. Writes that reschedule events are what exercise
      replacement. Uses `test_rng` like the CPU burn-in.
- **Cost**: a `poll()` per timed device, next to its `schedule_next`. Only for devices with
  time-driven state (PPU, timers): state that changes just because time passes, so "count
  every cycle" and "jump to the next event" are genuinely different implementations.
- **DMA gets no second implementation**, because it has no clock of its own: a transfer starts
  because something else happened (a register write, VBlank/HBlank, a timer overflow for the
  sound FIFOs). A polling DMA would check those triggers every tick, which is the same logic
  as reacting to the events, so comparing the two proves nothing. DMA is still covered as a
  consumer: both versions run the same DMA code, so a mistimed trigger (HBlank a cycle late)
  shows up as a divergence.
- **DMA adds sync points**: it's a second bus master. While a transfer runs the CPU is
  stalled, time advances by each DMA access, and events can come due mid-transfer (a long
  transfer can span an HBlank). Hence "after each DMA unit" in the sync points above, the same
  in both versions (`system.md` section 6).
- Structure: `Hardware` owns the mode (`Timing::{Scheduling, Polling}`, chosen in
  `Hardware::new`, fixed for the machine's lifetime) and it decides only which producer
  runs. Polling mode = advance one cycle at a time, call every timed device's `poll()`, then
  the same `run_due_events()`, with no `start` and no `schedule_next`; scheduling mode = jump
  `now` by access costs and let `start` / `schedule_next` keep the queue filled.
- Implemented for the PPU (`ppu/tests.rs`, `both_modes_handle_the_same_events`): the
  handled `(time, event)` streams of the two modes, logged by `Hardware` under `cfg(test)`,
  are compared over 10 frames of random sync points.
