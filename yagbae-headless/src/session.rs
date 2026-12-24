//! What a session runs against: the machine, the interrupt flag the transport sets on `0x03`,
//! the last stop reply (`?` answers with it), and the one place a `yagbae_core::Stop` becomes a
//! cause both the dispatcher and the monitor executor render. Shared by both.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use yagbae_core::watch::WatchHit;
use yagbae_core::{Gba, MachineState, Stop};

use crate::rsp::StopReply;

pub struct Session {
    pub gba: Gba,
    /// Where the file commands (`shot`, `save`, `replay`) find and write bare names.
    pub dir: PathBuf,
    /// `state save` / `state load` slots: whole-machine snapshots, in memory, for the session.
    pub slots: HashMap<String, MachineState>,
    /// Set by the transport when a bare `0x03` arrives; read by a running command to abort.
    pub interrupted: Arc<AtomicBool>,
    /// Why the target last stopped, for `?`. A plain SIGTRAP before anything has run.
    pub last_stop: StopReply,
}

impl Session {
    pub fn new(gba: Gba, dir: PathBuf) -> Session {
        Session {
            gba,
            dir,
            slots: HashMap::new(),
            interrupted: Arc::new(AtomicBool::new(false)),
            last_stop: StopReply::Trap,
        }
    }

    /// `Gba::run_until`, with the interrupt flag ORed into the condition. A `Stop::Condition`
    /// then means the condition held *or* an interrupt arrived; check `interrupted` to tell
    /// which.
    pub fn run_until(&mut self, max_steps: u64, mut condition: impl FnMut(&Gba) -> bool) -> Stop {
        let flag = self.interrupted.clone();
        self.gba
            .run_until(max_steps, |gba| condition(gba) || flag.load(Ordering::Relaxed))
    }

    /// Whether an interrupt (`0x03`) is pending.
    pub fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::Relaxed)
    }
}

/// Why the machine stopped, in the stub's own terms: the one mapping of `yagbae_core::Stop`. Each
/// layer renders it (`StopReason` for a monitor stop line, `StopReply` for RSP).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Halt {
    Frame,
    Break { addr: u32 },
    Watch(WatchHit),
    Stopped,
    /// A `run_until` condition held, or an interrupt arrived.
    Condition,
    StepLimit,
}

impl Halt {
    pub fn of(stop: Stop) -> Halt {
        match stop {
            Stop::FrameDone => Halt::Frame,
            Stop::Breakpoint(addr) => Halt::Break { addr },
            Stop::Watchpoint(hit) => Halt::Watch(hit),
            Stop::Stopped => Halt::Stopped,
            Stop::Condition => Halt::Condition,
            Stop::StepLimit => Halt::StepLimit,
        }
    }
}
