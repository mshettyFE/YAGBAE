//! Profiling: how often each address was accessed, and how, over the whole run. The counterpart
//! of tracing (`trace`), which keeps recent history in order; a profile keeps totals and no
//! order. See `design/debugging.md`, "Profiling".
//!
//! Recording knows nothing about the memory map: every bus access counts under its aligned
//! address, its size, and whether it was an instruction fetch, a data read or a write. Meaning
//! comes afterwards, by classifying the addresses: `Profile::filter` keeps the entries a
//! predicate accepts, and views like "missing hardware" are such filters, using the map.
//!
//! Off by default: recording is a map update on every access, including every fetch, so it's
//! switched on when wanted (`Gba::enable_profile`). Off, it costs one check per access.
//! Debugger peeks and pokes are never recorded.

use std::collections::HashMap;
use std::fmt;

use crate::state::Size;

/// What a bus access was for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccessKind {
    /// An instruction fetch (`Bus::fetch16` / `fetch32`).
    Fetch,
    /// A data read.
    Read,
    Write,
}

/// What a profile counts accesses by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccessKey {
    /// Aligned to `size`: the address the bus actually accessed.
    pub address: u32,
    pub size: Size,
    pub kind: AccessKind,
}

/// The counts, kept by `Hardware` while profiling is on.
#[derive(Clone, Debug, Default)]
pub(crate) struct ProfileCounts {
    counts: HashMap<AccessKey, u64>,
}

impl ProfileCounts {
    pub fn record(&mut self, key: AccessKey) {
        *self.counts.entry(key).or_insert(0) += 1;
    }

    /// The counts as a `Profile`, in address order.
    pub fn profile(&self) -> Profile {
        let mut entries: Vec<(AccessKey, u64)> = self.counts.iter().map(|(&key, &count)| (key, count)).collect();
        // Keys are unique, so an unstable sort is deterministic.
        entries.sort_unstable_by_key(|&(key, _)| (key.address, key.size, key.kind));
        Profile { entries }
    }
}

/// How often each `(address, size, kind)` was accessed: a copy, in address order (then size,
/// then kind).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub entries: Vec<(AccessKey, u64)>,
}

impl Profile {
    /// A view: only the entries `keep` accepts.
    pub fn filter(&self, keep: impl Fn(&AccessKey) -> bool) -> Profile {
        Profile { entries: self.entries.iter().filter(|(key, _)| keep(key)).copied().collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The total number of accesses counted.
    pub fn total(&self) -> u64 {
        self.entries.iter().map(|(_, count)| count).sum()
    }
}

/// One line per entry, e.g. `0x04000004  word  read   x5162`.
impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.is_empty() {
            return write!(f, "no accesses");
        }
        for (key, count) in &self.entries {
            let size = match key.size {
                Size::Byte => "byte",
                Size::Half => "half",
                Size::Word => "word",
            };
            let kind = match key.kind {
                AccessKind::Fetch => "fetch",
                AccessKind::Read => "read ",
                AccessKind::Write => "write",
            };
            writeln!(f, "{:#010x}  {size}  {kind}  x{count}", key.address)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
