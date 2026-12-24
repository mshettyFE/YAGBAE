//! The counts, filtering, and the text form.

use super::*;

fn key(address: u32, size: Size, kind: AccessKind) -> AccessKey {
    AccessKey { address, size, kind }
}

#[test]
fn counts_each_address_size_and_kind_separately() {
    let mut counts = ProfileCounts::default();
    counts.record(key(0x0400_0004, Size::Half, AccessKind::Read));
    counts.record(key(0x0400_0004, Size::Half, AccessKind::Read));
    counts.record(key(0x0400_0004, Size::Word, AccessKind::Read)); // a different size
    counts.record(key(0x0300_0000, Size::Word, AccessKind::Write));
    counts.record(key(0x0300_0000, Size::Word, AccessKind::Read)); // a different kind
    assert_eq!(
        counts.profile().entries,
        [
            (key(0x0300_0000, Size::Word, AccessKind::Read), 1),
            (key(0x0300_0000, Size::Word, AccessKind::Write), 1),
            (key(0x0400_0004, Size::Half, AccessKind::Read), 2),
            (key(0x0400_0004, Size::Word, AccessKind::Read), 1),
        ],
        "in address order, then size, then kind"
    );
    assert_eq!(counts.profile().total(), 5);
}

/// A filter is a view: the kept entries with their counts, the original untouched.
#[test]
fn filters_are_views() {
    let mut counts = ProfileCounts::default();
    counts.record(key(0x0800_0000, Size::Word, AccessKind::Fetch));
    counts.record(key(0x0300_0000, Size::Word, AccessKind::Read));
    let profile = counts.profile();
    let fetches = profile.filter(|k| k.kind == AccessKind::Fetch);
    assert_eq!(fetches.entries, [(key(0x0800_0000, Size::Word, AccessKind::Fetch), 1)]);
    assert_eq!(profile.entries.len(), 2, "the profile itself is unchanged");
    assert!(profile.filter(|_| false).is_empty());
}

#[test]
fn prints_one_line_per_entry() {
    assert_eq!(Profile::default().to_string(), "no accesses");
    let mut counts = ProfileCounts::default();
    counts.record(key(0x0400_0004, Size::Word, AccessKind::Read));
    counts.record(key(0x0800_0000, Size::Half, AccessKind::Fetch));
    assert_eq!(counts.profile().to_string(), "0x04000004  word  read   x1\n0x08000000  half  fetch  x1\n");
}
