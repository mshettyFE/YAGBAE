//! `BitSet` with a small enum of its own: membership, raw bits, the set operations, building
//! from members, and how it prints.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    Red = 0,
    Green = 1,
    Blue = 2,
}

impl Member for Color {
    const ALL: &'static [Color] = &[Color::Red, Color::Green, Color::Blue];
    fn position(self) -> u32 {
        self as u32
    }
}

type Colors = BitSet<Color>;

/// Members by their bit; bits past the last member are kept but aren't members.
#[test]
fn members_are_bits_and_other_bits_are_kept() {
    let set = Colors::from_bits(0b101 | 0x8000);
    assert_eq!(set.iter().collect::<Vec<_>>(), [Color::Red, Color::Blue]);
    assert!(set.contains(Color::Blue) && !set.contains(Color::Green));
    assert_eq!(set.bits(), 0x8005, "bit 15 kept");
    assert!(Colors::default().is_empty());
}

#[test]
fn insert_remove_intersect() {
    let mut set = Colors::default();
    set.insert(Color::Green);
    set.insert(Color::Green);
    set.insert(Color::Blue);
    assert_eq!(set.bits(), 0b110, "inserting twice is once");
    set.remove_all(Colors::from_bits(0b011));
    assert_eq!(set.iter().collect::<Vec<_>>(), [Color::Blue]);
    assert_eq!(set.intersection(Colors::from_bits(0b001)), Colors::default());
}

#[test]
fn built_from_members() {
    let set: Colors = [Color::Blue, Color::Red].into_iter().collect();
    assert_eq!(set, Colors::from_bits(0b101));
}

#[test]
fn prints_members_then_bits() {
    assert_eq!(format!("{:?}", Colors::from_bits(0b101 | 0x8000)), "{Red, Blue} (0x8005)");
}
