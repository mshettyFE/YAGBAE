//! What an RSP session runs against: the machine, the interrupt flag the transport sets on
//! `0x03`, and the last stop reply (`?` answers with it). Shared by the dispatcher and, later,
//! the monitor executor.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gba_core::Gba;

use crate::rsp::StopReply;

pub struct Session {
    pub gba: Gba,
    /// Set by the transport when a bare `0x03` arrives; read by a running command to abort.
    pub interrupted: Arc<AtomicBool>,
    /// Why the target last stopped, for `?`. A plain SIGTRAP before anything has run.
    pub last_stop: StopReply,
}

impl Session {
    pub fn new(gba: Gba) -> Session {
        Session {
            gba,
            interrupted: Arc::new(AtomicBool::new(false)),
            last_stop: StopReply::Trap,
        }
    }
}
