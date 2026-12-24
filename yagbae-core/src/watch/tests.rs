//! Matching: kinds, ranges against the bytes an access covers, and keeping the first hit.

use super::*;
use crate::state::Size;

fn access(address: u32, size: Size, kind: AccessKind) -> AccessKey {
    AccessKey { address, size, kind }
}

fn watch(range: RangeInclusive<u32>, kind: WatchKind) -> Watchpoint {
    Watchpoint { range, kind }
}

#[test]
fn kinds_match_like_gdbs() {
    let at = |kind| access(0x100, Size::Word, kind);
    for (watch_kind, read, write) in [(WatchKind::Read, true, false), (WatchKind::Write, false, true), (WatchKind::Access, true, true)] {
        let w = watch(0x100..=0x100, watch_kind);
        assert_eq!(w.matches(&at(AccessKind::Read)), read, "{watch_kind:?} on a read");
        assert_eq!(w.matches(&at(AccessKind::Write)), write, "{watch_kind:?} on a write");
        assert!(!w.matches(&at(AccessKind::Fetch)), "{watch_kind:?} never on a fetch");
    }
}

/// An access matches if any byte it covers is in the range.
#[test]
fn ranges_match_the_bytes_an_access_covers() {
    let w = watch(0x106..=0x107, WatchKind::Access);
    assert!(w.matches(&access(0x104, Size::Word, AccessKind::Read)), "a word covering the range's start");
    assert!(w.matches(&access(0x106, Size::Half, AccessKind::Read)));
    assert!(w.matches(&access(0x107, Size::Byte, AccessKind::Read)), "the range's last byte");
    assert!(!w.matches(&access(0x104, Size::Half, AccessKind::Read)), "just below");
    assert!(!w.matches(&access(0x108, Size::Word, AccessKind::Read)), "just above");
}

#[test]
fn the_top_of_memory_does_not_overflow() {
    let w = watch(0xFFFF_FFFF..=0xFFFF_FFFF, WatchKind::Access);
    assert!(w.matches(&access(0xFFFF_FFFC, Size::Word, AccessKind::Read)));
}

/// Only the first matching access is kept until taken; removing a watchpoint stops it matching.
#[test]
fn keeps_the_first_hit_until_taken() {
    let mut watches = Watches::default();
    let w = watch(0x100..=0x1FF, WatchKind::Write);
    watches.add(w.clone());
    watches.check(access(0x100, Size::Word, AccessKind::Read), 1); // wrong kind
    watches.check(access(0x104, Size::Word, AccessKind::Write), 2);
    watches.check(access(0x108, Size::Word, AccessKind::Write), 3);
    assert_eq!(watches.take_hit(), Some((access(0x104, Size::Word, AccessKind::Write), 2)));
    assert_eq!(watches.take_hit(), None, "taken");
    watches.remove(&w);
    assert!(watches.is_empty());
    watches.check(access(0x104, Size::Word, AccessKind::Write), 2);
    assert_eq!(watches.take_hit(), None);
}
