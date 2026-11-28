//! Watchpoints: stop when the program reads or writes an address range. See
//! `design/debugging.md`, "Watchpoints".
//!
//! Checked on the bus path, where each access's address, size, kind and value are all known
//! (`Hardware::read_as` / `write`). The CPU runs whole instructions, so a watchpoint stops
//! `Gba::run` *after* the instruction that made the access.
//!
//! Instruction fetches never match: stopping on code is what breakpoints are for. Debugger
//! peeks and pokes never match either.

use std::ops::RangeInclusive;

use crate::profile::{AccessKey, AccessKind};

/// Which accesses a watchpoint stops on (GDB's `rwatch`, `watch`, `awatch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchKind {
    Read,
    Write,
    /// Reads and writes.
    Access,
}

impl WatchKind {
    fn matches(self, kind: AccessKind) -> bool {
        match (self, kind) {
            (_, AccessKind::Fetch) => false,
            (WatchKind::Read, AccessKind::Read) | (WatchKind::Write, AccessKind::Write) => true,
            (WatchKind::Access, _) => true,
            _ => false,
        }
    }
}

/// Stop on any access of `kind` touching a byte in `range`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Watchpoint {
    pub range: RangeInclusive<u32>,
    pub kind: WatchKind,
}

impl Watchpoint {
    /// Whether `access` touches a watched byte. An access covers its aligned address and the
    /// bytes after it, so a word read at 0x0400_0004 touches 0x0400_0006 too.
    fn matches(&self, access: &AccessKey) -> bool {
        let last = access.address + (access.size.bytes() - 1);
        self.kind.matches(access.kind) && access.address <= *self.range.end() && *self.range.start() <= last
    }
}

/// The access that stopped `run` (`Stop::Watchpoint`). An instruction that makes several
/// matching accesses (`ldm`, `stm`) reports the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WatchHit {
    /// The address of the instruction that made the access.
    pub pc: u32,
    /// What was accessed, and how: the aligned address the bus reached, the size, and whether
    /// it was a read or a write.
    pub access: AccessKey,
    /// The value read, or the value written (before any byte-write quirk of the target).
    pub value: u32,
}

/// The watchpoints, and the first hit since it was last taken. Kept by `Hardware`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Watches {
    watchpoints: Vec<Watchpoint>,
    hit: Option<(AccessKey, u32)>,
}

impl Watches {
    pub fn is_empty(&self) -> bool {
        self.watchpoints.is_empty()
    }

    pub fn add(&mut self, watchpoint: Watchpoint) {
        self.watchpoints.push(watchpoint);
    }

    pub fn remove(&mut self, watchpoint: &Watchpoint) {
        self.watchpoints.retain(|w| w != watchpoint);
    }

    /// Note `access` (with the `value` it moved) if a watchpoint matches and nothing is
    /// noted yet.
    pub fn check(&mut self, access: AccessKey, value: u32) {
        if self.hit.is_none() && self.watchpoints.iter().any(|w| w.matches(&access)) {
            self.hit = Some((access, value));
        }
    }

    /// The first hit since the last call, if any.
    pub fn take_hit(&mut self) -> Option<(AccessKey, u32)> {
        self.hit.take()
    }
}

#[cfg(test)]
mod tests;
