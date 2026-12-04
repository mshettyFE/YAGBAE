//! The backgrounds' order: hand-written cases as readable examples, then every combination of
//! enables and priorities against a reference that works the order out a different way.

use super::*;
use Layer::{Backdrop, Bg0, Bg1, Bg2, Bg3, Obj};

fn layers(members: &[Layer]) -> Layers {
    members.iter().copied().collect()
}

fn all_backgrounds() -> Layers {
    layers(&[Bg0, Bg1, Bg2, Bg3])
}

#[test]
fn lower_priority_numbers_are_in_front() {
    let order = sort_backgrounds(all_backgrounds(), [3, 0, 2, 1]);
    assert_eq!(order.as_slice(), [Bg1, Bg3, Bg2, Bg0]);
}

/// BG0 and BG1 both priority 2: BG0 in front.
#[test]
fn a_tie_puts_the_lower_background_number_in_front() {
    let order = sort_backgrounds(all_backgrounds(), [2, 2, 0, 3]);
    assert_eq!(order.as_slice(), [Bg2, Bg0, Bg1, Bg3]);
}

/// Every background at one priority: plain number order.
#[test]
fn all_tied_is_number_order() {
    for priority in 0..=LOWEST_PRIORITY {
        let order = sort_backgrounds(all_backgrounds(), [priority; BACKGROUND_COUNT]);
        assert_eq!(order.as_slice(), [Bg0, Bg1, Bg2, Bg3], "all at {priority}");
    }
}

#[test]
fn disabled_backgrounds_are_left_out_whatever_their_priority() {
    let order = sort_backgrounds(layers(&[Bg1, Bg3]), [0, 2, 0, 1]);
    assert_eq!(order.as_slice(), [Bg3, Bg1]);
}

#[test]
fn nothing_enabled_is_an_empty_order() {
    assert_eq!(sort_backgrounds(Layers::default(), [0; BACKGROUND_COUNT]).as_slice(), []);
}

/// OBJ and the backdrop aren't sorted here, so `DISPCNT`'s enables can be passed as they are.
#[test]
fn obj_and_the_backdrop_are_left_out() {
    let order = sort_backgrounds(layers(&[Bg2, Obj, Backdrop]), [0; BACKGROUND_COUNT]);
    assert_eq!(order.as_slice(), [Bg2]);
}

/// `DISPCNT` bits 8–12 shifted down are BG0–OBJ, in `Layer`'s bit order.
#[test]
fn dispcnt_enables_shifted_down_are_layers() {
    let dispcnt: u16 = 0x1500; // BG0, BG2, OBJ
    assert_eq!(Layers::from_bits(dispcnt >> 8), layers(&[Bg0, Bg2, Obj]));
}

/// The reference: no sort at all. Go through the priorities front to back, and at each one take
/// the enabled backgrounds with it in number order.
fn reference(enabled: Layers, priorities: [u8; BACKGROUND_COUNT]) -> Vec<Layer> {
    let mut order = Vec::new();
    for priority in 0..=LOWEST_PRIORITY {
        for (number, layer) in Layer::BACKGROUNDS.into_iter().enumerate() {
            if enabled.contains(layer) && priorities[number] == priority {
                order.push(layer);
            }
        }
    }
    order
}

/// Every set of enabled backgrounds (16) with every priority for each (4⁴) should match reference

#[test]
fn every_combination_matches_the_reference() {
    let priority_values = u32::from(LOWEST_PRIORITY) + 1;
    for enables in 0..1u16 << BACKGROUND_COUNT {
        let enabled = Layers::from_bits(enables);
        for packed in 0..priority_values.pow(BACKGROUND_COUNT as u32) {
            let mut priorities = [0; BACKGROUND_COUNT];
            for (number, priority) in priorities.iter_mut().enumerate() {
                *priority = (packed / priority_values.pow(number as u32) % priority_values) as u8;
            }
            assert_eq!(
                sort_backgrounds(enabled, priorities).as_slice(),
                reference(enabled, priorities),
                "enabled {enabled:?}, priorities {priorities:?}"
            );
        }
    }
}
