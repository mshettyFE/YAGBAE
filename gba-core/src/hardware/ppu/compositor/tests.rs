//! The compositor's ordering. For the backgrounds' order and for the top two pixels:
//! hand-written cases as readable examples, then every combination against a reference that
//! works the answer out a different way.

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
fn every_sort_matches_the_reference() {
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

// The top two pixels.

const BACKDROP: u16 = 0x7FFF;

/// A distinct colour per layer, so a result's colour shows which layer it came from too.
fn color_of(layer: Layer) -> u16 {
    0x0100 + layer as u16
}

fn opaque(layer: Layer, priority: u8) -> Candidate {
    Candidate { layer, priority, color: Some(color_of(layer)) }
}

fn transparent(layer: Layer, priority: u8) -> Candidate {
    Candidate { layer, priority, color: None }
}

fn pixel(layer: Layer) -> Opaque {
    Opaque { layer, color: color_of(layer) }
}

const BACKDROP_PIXEL: Opaque = Opaque { layer: Backdrop, color: BACKDROP };

/// BG0 and BG1 both priority 2: BG0 in front, BG1 under it.
#[test]
fn tied_backgrounds_go_by_number() {
    let backgrounds = [opaque(Bg0, 2), opaque(Bg1, 2)];
    assert_eq!(top_two(&backgrounds, transparent(Obj, 0), BACKDROP), (pixel(Bg0), Some(pixel(Bg1))));
}

/// A sprite and a background, both priority 1: the sprite in front.
#[test]
fn obj_wins_a_tie_with_a_background() {
    let backgrounds = [opaque(Bg0, 1)];
    assert_eq!(top_two(&backgrounds, opaque(Obj, 1), BACKDROP), (pixel(Obj), Some(pixel(Bg0))));
}

/// An OBJ pixel of priority 3 under a priority-1 background: the background in front, the OBJ
/// pixel under it (still there for blending).
#[test]
fn a_worse_priority_obj_goes_behind() {
    let backgrounds = [opaque(Bg2, 1)];
    assert_eq!(top_two(&backgrounds, opaque(Obj, 3), BACKDROP), (pixel(Bg2), Some(pixel(Obj))));
}

/// OBJ lands between backgrounds: in front of the priority-2 one, behind the priority-0 one.
#[test]
fn obj_goes_between_backgrounds_by_priority() {
    let backgrounds = [transparent(Bg3, 0), opaque(Bg1, 2)];
    assert_eq!(top_two(&backgrounds, opaque(Obj, 1), BACKDROP), (pixel(Obj), Some(pixel(Bg1))));
}

/// A transparent pixel lets the next layer through.
#[test]
fn transparent_pixels_are_skipped() {
    let backgrounds = [transparent(Bg0, 0), opaque(Bg1, 1), transparent(Bg2, 2), opaque(Bg3, 3)];
    assert_eq!(top_two(&backgrounds, transparent(Obj, 0), BACKDROP), (pixel(Bg1), Some(pixel(Bg3))));
}

/// One opaque layer: the backdrop is under it.
#[test]
fn the_backdrop_is_second_under_a_lone_layer() {
    let backgrounds = [opaque(Bg0, 3)];
    assert_eq!(top_two(&backgrounds, transparent(Obj, 0), BACKDROP), (pixel(Bg0), Some(BACKDROP_PIXEL)));
}

/// Everything transparent (or nothing enabled): the backdrop, with nothing under it.
#[test]
fn nothing_opaque_is_the_backdrop_alone() {
    let backgrounds = [transparent(Bg0, 0), transparent(Bg1, 0)];
    assert_eq!(top_two(&backgrounds, transparent(Obj, 0), BACKDROP), (BACKDROP_PIXEL, None));
    assert_eq!(top_two(&[], transparent(Obj, 0), BACKDROP), (BACKDROP_PIXEL, None));
}

/// The reference: every candidate in one list, sorted whole by `(priority, OBJ first,
/// background number)`, transparent ones dropped, the backdrop appended, the first two taken.
fn top_two_reference(backgrounds: &[Candidate], obj: Candidate) -> (Opaque, Option<Opaque>) {
    let mut all: Vec<Candidate> = backgrounds.iter().copied().chain([obj]).collect();
    all.sort_by_key(|candidate| (candidate.priority, candidate.layer != Obj, candidate.layer as u8));
    let mut opaque = all
        .into_iter()
        .filter_map(|candidate| candidate.color.map(|color| Opaque { layer: candidate.layer, color }))
        .chain([BACKDROP_PIXEL]);
    (opaque.next().unwrap(), opaque.next())
}

/// What one background is at a pixel: off, on but transparent here, or on and opaque.
#[derive(Clone, Copy, Debug)]
enum Background {
    Disabled,
    Transparent,
    Opaque,
}

/// Every state and priority for each background (12⁴) with every OBJ priority, transparent or
/// not (8): 165,888 cases. Through `sort_backgrounds`, as the renderer will call them.
#[test]
fn every_top_two_matches_the_reference() {
    const STATES: [Background; 3] = [Background::Disabled, Background::Transparent, Background::Opaque];
    let priority_values = usize::from(LOWEST_PRIORITY) + 1;
    let per_background = STATES.len() * priority_values;
    for packed in 0..per_background.pow(BACKGROUND_COUNT as u32) {
        let mut states = [Background::Disabled; BACKGROUND_COUNT];
        let mut priorities = [0; BACKGROUND_COUNT];
        for number in 0..BACKGROUND_COUNT {
            let digit = packed / per_background.pow(number as u32) % per_background;
            states[number] = STATES[digit / priority_values];
            priorities[number] = (digit % priority_values) as u8;
        }
        let enabled: Layers = Layer::BACKGROUNDS
            .into_iter()
            .filter(|&layer| !matches!(states[layer as usize], Background::Disabled))
            .collect();
        let candidate = |layer: Layer| {
            let priority = priorities[layer as usize];
            if matches!(states[layer as usize], Background::Opaque) { opaque(layer, priority) } else { transparent(layer, priority) }
        };
        let backgrounds: Vec<Candidate> = sort_backgrounds(enabled, priorities).as_slice().iter().map(|&layer| candidate(layer)).collect();
        for obj_priority in 0..=LOWEST_PRIORITY {
            for obj in [opaque(Obj, obj_priority), transparent(Obj, obj_priority)] {
                assert_eq!(
                    top_two(&backgrounds, obj, BACKDROP),
                    top_two_reference(&backgrounds, obj),
                    "backgrounds {backgrounds:?}, obj {obj:?}"
                );
            }
        }
    }
}
